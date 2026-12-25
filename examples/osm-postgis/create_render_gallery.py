#!/usr/bin/env python3
"""Render reproducible, attributed WMS gallery panels from prepared Monaco presets.

Uses the running server's real WMS pipeline (CPU), aligned XYZ blocks and the
same viewport and each preset’s active layers. No external tile providers.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from urllib.request import urlopen

from PIL import Image, ImageDraw, ImageFont

from materialize_preset import PRESETS
from render_topographic_example import render

ROOT = Path(__file__).resolve().parents[2]
# Three genuinely different geographic windows. All four presets in a row
# use exactly the same center, z, extent, buffer and WMS layer selection rule.
VIEWS = (
    ('z15', (7.427, 43.739), 15, 'Обзор · Монако', 'Рельеф, береговая линия и сеть дорог'),
    ('z17', (7.4254, 43.7357), 17, 'Порт Эркюль', 'Гавань, застройка, транспорт и горизонтали'),
    ('z19', (7.4271, 43.7396), 19, 'Монте-Карло', 'Входы, деревья, локальные объекты и подписи'),
)
TERRAIN_VIEWS = (
    ('terrain-color', ('relief', 'water', 'coastline'), 'Цвет высот · z9'),
    ('terrain-shade', ('paper-background', 'hillshade-light', 'water', 'coastline'), 'Белый фон + отмывка · z15'),
    ('terrain-contours', ('paper-background', 'hillshade-light', 'water', 'coastline', 'contours', 'index-contours', 'heights'), 'Отмывка + горизонтали · z15'),
)
NAMES = {'russian-topo': 'Русская топография', 'osm-overview': 'OSM-inspired',
         'usgs-civil': 'USGS-inspired', 'european-topo': 'Европейский'}
PAPER, INK, SECONDARY = '#f6f5ee', '#263c35', '#516b60'
FONT_DIR = Path('/usr/share/fonts/truetype/dejavu')
SHORT_CREDIT = '© OpenStreetMap contributors · Copernicus GLO30 DSM · WMS / EPSG:3857'


def font(size, bold=False):
    return ImageFont.truetype(str(FONT_DIR / ('DejaVuSans-Bold.ttf' if bold else 'DejaVuSans.ttf')), size)


def multiline(draw, text, left, top, maxwidth, size=12):
    f = font(size)
    line = ''
    for word in text.split():
        trial = f'{line} {word}'.strip()
        if line and draw.textlength(trial, font=f) > maxwidth:
            draw.text((left, top), line, font=f, fill=SECONDARY)
            line, top = word, top + size + 5
        else:
            line = trial
    if line:
        draw.text((left, top), line, font=f, fill=SECONDARY)
        top += size + 5
    return top


def save_panel(image, path):
    # Add an attribution strip below, without covering or resampling map pixels.
    panel = Image.new('RGB', (image.width, image.height + 24), PAPER)
    panel.paste(image, (0, 0))
    d = ImageDraw.Draw(panel)
    d.text((7, image.height + 5), SHORT_CREDIT, font=font(11), fill=INK)
    panel.save(path, format='WEBP', quality=88, method=5)


def render_scope(base, preset, raw, assets):
    with urlopen(base + '/layers', timeout=5) as res:
        layers = json.load(res)
    with urlopen(base + '/healthz', timeout=5) as res:
        credit = json.load(res).get('attribution') or ''
    if not credit:
        raise RuntimeError('missing source attribution')
    for key, center, z, _, _ in VIEWS:
        im = render(base, layers, center, z, 3, 2, shared=True)
        write_render(im, f'{preset}-{key}', raw, assets)
        print(f'PASS {preset} {key}', flush=True)
    if preset == 'russian-topo':
        for name, ids, _ in TERRAIN_VIEWS:
            selected = [layer for layer in layers if layer['id'] in ids]
            im = render(base, selected, (7.422, 43.744), 9 if name=='terrain-color' else 15, 3, 2)
            write_render(im, name, raw, assets)
            print(f'PASS {name}', flush=True)
    return credit


def run_preset(binary, source, preset, raw, assets, seeded=False):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = {k: v for k, v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(source / ('config.seed.json' if seeded else 'config.json')), MAP_DEM_CONFIG=str(source / 'dem-registry.json'),
               MAP_PATTERNS_DIR=str(source / 'patterns'), MAP_PROJECTS_DIR=str(source / 'projects'),
               MAP_BIND=f'127.0.0.1:{port}', MAP_RENDERER='cpu', MAP_AI_ENABLE='0',
               MAP_EXAMPLE_SEED_PRESETS='1' if seeded else '0')
    with (raw / f'{preset}.log').open('wb') as log:
        proc = subprocess.Popen([str(binary)], cwd=ROOT, env=env, stdout=log, stderr=log)
        try:
            for _ in range(240):
                if proc.poll() is not None:
                    raise RuntimeError(f'{preset}: server exited')
                try:
                    with urlopen(base + '/healthz', timeout=2) as res:
                        json.load(res)
                    break
                except OSError:
                    time.sleep(.25)
            else:
                raise RuntimeError(f'{preset}: startup timeout')
            if not seeded:
                return render_scope(base, preset, raw, assets)
            with urlopen(base + '/api/projects', timeout=10) as res:
                projects = {p['id'] for p in json.load(res)['projects']}
            expected = {'example-' + key for key in PRESETS}
            if not expected <= projects:
                raise RuntimeError(f'example projects missing: {expected - projects}')
            return [render_scope(base + '/api/projects/example-' + key, key, raw, assets)
                    for key in PRESETS]
        finally:
            proc.terminate()
            proc.wait(timeout=15)


def write_render(im, name, raw, assets):
    if im.size != (768, 512) or all(lo == hi for lo, hi in im.getextrema()):
        raise ValueError(f'unexpected or blank WMS image: {name}')
    im.save(raw / f'{name}.png')
    save_panel(im, assets / f'{name}.webp')


def sheet(raw, path, title, subtitle, items, credit, columns=2):
    w, h = 768, 512
    margin, gap, header, label, foot = 28, 20, 100, 34, 120
    rows = (len(items) + columns - 1) // columns
    width = columns * w + (columns - 1) * gap + margin * 2
    height = header + rows * (h + label) + (rows - 1) * gap + foot
    canvas = Image.new('RGB', (width, height), PAPER)
    d = ImageDraw.Draw(canvas)
    d.text((margin, 18), 'MAP TILE RENDER GPU / КАРТОГРАФИЧЕСКАЯ СТУДИЯ', font=font(15, True), fill=SECONDARY)
    d.text((margin, 42), title, font=font(31, True), fill=INK)
    d.text((margin, 78), subtitle, font=font(15), fill=SECONDARY)
    for i, (name, caption) in enumerate(items):
        x = margin + (i % columns) * (w + gap)
        y = header + (i // columns) * (h + label + gap)
        d.text((x, y + 6), caption, font=font(18, True), fill=INK)
        im = Image.open(raw / (name + '.png')).convert('RGB')
        canvas.paste(im, (x, y + label))
        d.rectangle((x, y + label, x + w - 1, y + label + h - 1), outline='#9aa99b')
    top = height - foot + 16
    top = multiline(d, 'WMS · EPSG:3857 · 768 × 512 пикселей на карту, без масштабирования изображения. Современные гражданские стили, не официальные топографические листы.', margin, top, width - 2*margin, 14)
    top = multiline(d, credit, margin, top + 8, width - 2*margin, 12)
    if top > height:
        raise ValueError('attribution does not fit')
    canvas.save(path, optimize=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, required=True)
    sources = p.add_mutually_exclusive_group(required=True)
    sources.add_argument('--root-prefix', help='Prefix of four prepared preset directories')
    sources.add_argument('--seeded-root', type=Path, help='One prepared directory; auto-create all four scoped styles')
    p.add_argument('--raw', type=Path, required=True)
    p.add_argument('--assets', type=Path, required=True)
    p.add_argument('--sheets', type=Path, required=True)
    p.add_argument('--workers', type=int, choices=(1, 2), default=2)
    a = p.parse_args()
    for dst in (a.raw, a.assets, a.sheets):
        dst.mkdir(parents=True, exist_ok=True)
    if a.seeded_root:
        credits = run_preset(a.binary.resolve(), a.seeded_root.resolve(), 'seeded', a.raw, a.assets, seeded=True)
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=a.workers) as executor:
            futures = [executor.submit(run_preset, a.binary.resolve(), Path(a.root_prefix + preset).resolve(), preset, a.raw, a.assets) for preset in PRESETS]
            credits = [f.result() for f in futures]
    if len(set(credits)) != 1:
        raise ValueError('attribution differs across presets')
    for key, _, _, title, subtitle in VIEWS:
        sheet(a.raw, a.sheets / f'monaco-gallery-{key}.png', f'{title} · {key.upper()}',
              subtitle + ' · одинаковый охват и масштаб', [(f'{preset}-{key}', NAMES[preset]) for preset in PRESETS], credits[0])
    sheet(a.raw, a.sheets / 'monaco-gallery-terrain.png', 'Рельеф · три этапа', 'Монако · Z15 · одинаковая область и исходная модель высот',
          [(name, title) for name, _, title in TERRAIN_VIEWS], credits[0], columns=3)
    print('PASS: 12 style panels, 3 terrain panels, 4 comparison sheets', flush=True)


if __name__ == '__main__':
    main()
