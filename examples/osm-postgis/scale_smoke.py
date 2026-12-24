#!/usr/bin/env python3
"""Real CPU WMS smoke for all four portable presets, at each XYZ z1..20.

Prepare separate example directories using --preset before running. Tests the
vector composition (including common labels and points); raster relief is
verified by render_topographic_example.py. No external calls.
"""
import argparse, concurrent.futures, io, json, math, os, socket, subprocess, time
from pathlib import Path
from urllib.request import urlopen
from urllib.parse import urlencode
from PIL import Image
from materialize_preset import PRESETS

HALF=20037508.342789244

def run(binary,root,preset,out):
    config=root/'config.json'
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    url=f'http://127.0.0.1:{port}'
    env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(config),MAP_DEM_CONFIG=str(root/'dem-registry.json'),
        MAP_PATTERNS_DIR=str(root/'patterns'),MAP_PROJECTS_DIR=str(root/'projects'),
        MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0')
    with (out/(preset+'.log')).open('wb') as log:
        proc=subprocess.Popen([str(binary)],cwd=Path(__file__).resolve().parents[2],env=env,stdout=log,stderr=log)
        try:
            for _ in range(160):
                if proc.poll() is not None:raise RuntimeError(f'{preset} server exited')
                try:
                    with urlopen(url+'/layers',timeout=2) as r: layers=json.load(r)
                    break
                except OSError:time.sleep(.25)
            else:raise RuntimeError('startup timeout')
            assert len(layers)==26
            for z in range(1,21):
                n=2**z;span=2*HALF/n
                x=int((7.427101+180)/360*n)
                y=int((1-math.asinh(math.tan(math.radians(43.7396)))/math.pi)/2*n)
                bbox=[-HALF+x*span,HALF-(y+1)*span,-HALF+(x+1)*span,HALF-y*span]
                ids=[l['id'] for l in layers if l['visible'] and l['kind'] not in ('raster','hillshade') and l['min_zoom']<=z<=l['max_zoom']]
                assert ids and 'places' in ids
                q=urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS=','.join(ids),STYLES='',FORMAT='image/png',TRANSPARENT='FALSE',DECLUTTER='shared',BUFFER=1,PRIORITIES=','.join(str(i) for i in range(len(ids)))))
                with urlopen(url+'/wms?'+q,timeout=120) as r:
                    im=Image.open(io.BytesIO(r.read())).convert('RGB');assert im.size==(256,256)
                # Proof that this isn't an empty raster or HTTP error; z1 country is a real label.
                assert im.getextrema()!=((255,255),(255,255),(255,255)),(preset,z)
                if z in (1,5,10,15,20):im.save(out/f'{preset}-z{z}.png')
                print(f'{preset}: z{z} PASS ({len(ids)} layers)',flush=True)
        finally:
            proc.terminate();proc.wait(timeout=10)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--root-prefix',required=True)
    parser.add_argument('--out',type=Path,required=True)
    args=parser.parse_args();args.out.mkdir(parents=True,exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as executor:
        tasks=[executor.submit(run,args.binary.resolve(),Path(args.root_prefix+p).resolve(),p,args.out) for p in PRESETS]
        for task in tasks:task.result()
    print('PASS: 80 real WMS compositions, 4 styles x 20 zooms')
if __name__=='__main__':main()
