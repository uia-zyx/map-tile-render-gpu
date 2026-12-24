import {useEffect,useState} from 'react';
import {ArrowRight,ArrowUpRight,Layers3,Mountain,Database,Braces,Box,Map,Activity,Download,BookOpen} from 'lucide-react';
import type {Health} from './types';
import './landing.css';
const ASSETS='/assets/showcase/';
const configCommand='python examples/osm-postgis/prepare_topographic_example.py --out ./monaco-example';
export function LandingPage(){
 const [health,setHealth]=useState<Health|null>(null);
 useEffect(()=>{const controller=new AbortController();fetch('/healthz',{signal:controller.signal}).then(r=>r.ok?r.json():null).then(v=>{if(v?.status==='ok')setHealth(v)}).catch(()=>{});return()=>controller.abort();},[]);
 return <div className="landing">
  <header className="landing-nav"><a className="landing-brand" href="/"><span><Layers3 size={24}/></span> MAP TILE <b>STUDIO</b></a><nav aria-label="Навигация по продукту"><a href="#cartography">Картография</a><a href="#engine">Движок</a><a href="#api">API</a></nav><a className="landing-button small-button" href="/studio">Открыть студию <ArrowUpRight size={17}/></a></header>
  <main>
   <section className="landing-hero">
    <div className="hero-copy"><div className="hero-kicker"><span className="hero-dot"/> Картографический сервер · Rust / WebGPU</div>
      <h1>Геоданные.<br/> <em>Видимые детали.</em></h1>
      <p>Создавайте выразительные топографические карты из реальных векторов и цифровых моделей высот. Настраивайте картографию в браузере, публикуйте через XYZ и WMS.</p>
      <div className="hero-actions"><a className="landing-button" href="/studio">Открыть Map Studio <ArrowRight size={20}/></a><a className="landing-outline" href="/docs"><BookOpen size={19}/> Документация</a></div>
      <div className="hero-status"><Activity size={17}/> {health?'Сервер доступен · '+(health.software?'software GPU':health.backend?.toUpperCase()??'OK'):'Проверка статуса сервера'}<span>EPSG:3857 · PNG 256</span></div>
    </div>
    <figure className="hero-map"><img src={ASSETS+'overview.webp'} alt="Топографическая карта Монако с дорогами, застройкой, рельефом и горизонталями"/><div className="hero-map-caption"><span><Map size={19}/> Монако · гражданская топография</span><strong>20 / 100 м</strong></div></figure>
   </section>
   <section className="landing-section" id="cartography">
    <div className="land-section-heading"><div><p className="section-kicker">КАРТОГРАФИЯ</p><h2>Рельеф, который можно читать.</h2></div><p>Поверхностная модель Copernicus GLO30, данные OpenStreetMap и оригинальная палитра по мотивам советских условных знаков 1983 года.</p></div>
    <div className="landing-gallery"><figure><img src={ASSETS+'terrain.webp'} alt="Цветной рельеф Монако с отмывкой и горизонталями"/><figcaption><Mountain size={21}/><div><h3>Отмывка и горизонтали</h3><p>Изолинии 20 м; утолщённые 100 м. Цветовая основа остаётся видимой в свету и тени.</p></div></figcaption></figure><figure><img src={ASSETS+'detail.webp'} alt="Детализированная городская топографическая карта Монако"/><figcaption><Layers3 size={21}/><div><h3>Городская детализация</h3><p>26 тематических слоёв: дороги, здания, леса, остановки, деревья, локальные объекты и подписи по масштабу.</p></div></figcaption></figure></div>
    <div className="landing-video"><div><p className="section-kicker">ДЕМОНСТРАЦИЯ</p><h2>От высот к готовой карте.</h2><p>Короткий ролик на основе фактических PNG, отрендеренных сервером через WMS: цветовая основа, рельеф и итоговый топографический вид.</p><a className="landing-outline" href="/studio">Попробовать в студии <ArrowRight size={17}/></a></div><video controls playsInline preload="metadata" poster={ASSETS+'terrain.webp'} src={ASSETS+'showcase.mp4'} aria-label="Демонстрация топографической визуализации"/></div>
    <details className="landing-credits"><summary>Источники карт и ограничения</summary>© OpenStreetMap contributors (ODbL 1.0, <a href="https://www.openstreetmap.org/copyright">атрибуция</a>); Geofabrik 2026-12-22. produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30. ЦМР около 30 м; высоты поверхности ориентировочные, не официальная топографическая съёмка. Изображения — сохранённые результаты автономного примера, не обязательно карта текущего проекта.</details>
   </section>
   <section className="landing-section engine-section" id="engine"><div className="land-section-heading"><div><p className="section-kicker">ДВИЖОК</p><h2>Одна платформа для картографического конвейера.</h2></div></div><div className="engine-grid">
    {[[<Box/>, 'Rust · CPU/GPU','Независимый CPU-рендерер и WebGPU с выбором доступного адаптера.'],[<Database/>, 'Геоданные','GeoJSON, PostGIS, геопривязанные GDAL-растры и цифровые модели высот.'],[<Layers3/>, 'Стили и проекты','Редактор слоёв, подписей, условных знаков, прозрачности и групп.'],[<Download/>, 'Экспорт','PNG XYZ, WMS и пакетная выгрузка тайлов в ZIP.']].map(([icon,title,copy])=><article key={String(title)}><span className="engine-icon">{icon}</span><h3>{title}</h3><p>{copy}</p></article>)}
   </div></section>
   <section className="landing-section api-section" id="api"><div><p className="section-kicker">API И ИНТЕГРАЦИИ</p><h2>Подключите карты<br/>к своему приложению.</h2><p>Получайте каталог слоёв, TileJSON и легенду, используйте WMS или прямой запрос тайла. Поддержка изолированных проектов.</p><a className="landing-outline" href="/docs">Открыть справочник <ArrowUpRight size={18}/></a></div><div className="api-card"><div className="api-card-head"><Braces/> REST / XYZ <span>HTTP</span></div>{[['GET','/healthz'],['GET','/layers'],['GET','/tilejson/{id}'],['GET','/legend'],['GET','/tiles/{id}/{z}/{x}/{y}.png'],['GET','/wms?REQUEST=GetCapabilities'],['POST','/terrain/preview']].map(([method,path])=><div className="api-endpoint" key={path}><code>{method}</code><span>{path}</span></div>)}<a href="/layers" target="_blank" rel="noreferrer">Каталог текущего сервера <ArrowUpRight size={15}/></a></div></section>
   <section className="landing-section launch-section"><h2>Начните с готового примера.</h2><p>Автономная топографическая карта Монако из закреплённых открытых данных. Подготовка без базы данных.</p><code>{configCommand}</code><a className="landing-button" href="/studio">Открыть студию <ArrowRight size={18}/></a></section>
  </main>
  <footer className="landing-footer"><a className="landing-brand" href="/"><span><Layers3 size={21}/></span> MAP TILE <b>STUDIO</b></a><span>Rust · WMS · XYZ · OpenLayers</span><a href="/docs">Документация</a></footer>
 </div>;
}
