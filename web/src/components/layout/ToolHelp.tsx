import {useEffect,useLayoutEffect,useRef,useState} from 'react';
import {createPortal} from 'react-dom';
import {CircleHelp} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {helpFor,helpPosition,type HelpVisual} from '../../domain/ui/toolHelp';
import './toolHelp.css';

// One small inline vector illustration per state; no image requests, map queries,
// WebGL contexts, or per-control listeners. These are labelled schematic examples.
function Diagram({kind,after}:{kind:HelpVisual;after:boolean}){
 const road=<path d="M-6 61 48 30 88 38 132 7" fill="none" stroke="#b6a48b" strokeWidth="7"/>;
 const park=<path d="M4 5 38 3 52 21 24 36 4 25Z" fill="#a8cb9b"/>;
 const houses=<g fill="#a49a87" stroke="#8d806e" strokeWidth=".5"><rect x="64" y="10" width="13" height="9"/><rect x="81" y="17" width="12" height="9"/><rect x="65" y="44" width="15" height="11"/></g>;
 const map=<>{park}{road}{houses}<path d="M-4 48C12 40 14 63 42 57S85 20 128 44" stroke="#6eabc7" strokeWidth="3" fill="none"/></>;
 const marks=<g fill="#2c69a7"><circle cx="25" cy="19" r="3"/><circle cx="43" cy="39" r="3"/><circle cx="70" cy="31" r="3"/><circle cx="99" cy="18" r="3"/><circle cx="91" cy="53" r="3"/></g>;
 const sheet=<g><rect x="23" y="5" width="74" height="59" rx="2" fill="#fffdf5" stroke="#867c68"/><svg x="29" y="12" width="62" height="41" viewBox="0 0 120 68">{map}</svg><path d="M29 32H91M60 12V53" stroke="#8a8b7b" strokeWidth=".55"/><path d="M31 58H53M75 58H89" stroke="#4f5c5a" strokeWidth="2"/></g>;
 const tiles=<g fill="#c6d9cd" stroke="#6f968a" strokeWidth="1"><rect x="21" y="12" width="29" height="22" rx="2"/><rect x="53" y="12" width="29" height="22" rx="2"/><rect x="21" y="36" width="29" height="22" rx="2"/><rect x="53" y="36" width="29" height="22" rx="2"/></g>;
 const db=<g fill="#c0d5ea" stroke="#537eaa" strokeWidth="1.5"><path d="M34 16V50C34 60 86 60 86 50V16Z"/><ellipse cx="60" cy="16" rx="26" ry="8"/><path d="M34 31C34 41 86 41 86 31M34 43C34 53 86 53 86 43" fill="none"/></g>;
 const file=<g><path d="M41 8H72L85 21V60H41Z" fill="#fff" stroke="#59768d" strokeWidth="1.5"/><path d="M72 8V21H85M48 33H77M48 42H77M48 51H68" fill="none" stroke="#59768d" strokeWidth="2"/></g>;
 let content:React.ReactNode;
 switch(kind){
  case 'zoom':case 'zoom-out':{const detail=kind==='zoom'?after:!after;content=detail?<g transform="translate(-44 -22) scale(1.75)">{map}</g>:map;break;}
  case 'extent':content=<>{map}{after&&<rect x="31" y="12" width="64" height="43" rx="2" fill="#448af326" stroke="#286fba" strokeWidth="2" strokeDasharray="4 3"/>}</>;break;
  case 'layers':content=after?<>{map}{marks}</>:<g stroke="#6c9587" strokeWidth="1.4"><path d="m18 40 42-16 42 16-42 17Z" fill="#c2d7cd"/><path d="m18 30 42-16 42 16-42 17Z" fill="#e9d8b7"/><path d="m18 20 42-16 42 16-42 17Z" fill="#adcea5"/></g>;break;
  case 'filter':case 'visibility':content=<>{map}<g fill="#3572ad"><circle cx="25" cy="19" r="4"/><circle cx="70" cy="31" r="4"/><circle cx="91" cy="53" r="4"/></g>{!after&&<g fill="#c17b44"><rect x="39" y="35" width="8" height="8"/><rect x="95" y="14" width="8" height="8"/></g>}</>;break;
  case 'simplify':content=<><path d={after?'M5 56 35 18 70 40 114 9':'M5 56 12 52 15 42 23 45 26 32 35 18 42 24 47 20 52 32 59 27 70 40 81 33 84 23 91 28 99 14 104 18 114 9'} stroke="#247bac" strokeWidth="3" fill="none" strokeLinejoin="round"/></>;break;
  case 'label':content=<>{map}{after&&<g fontSize="10" fontFamily="system-ui" fontWeight="600" fill="#39484a"><text x="12" y="18" paintOrder="stroke" stroke="#fffdf5" strokeWidth="3">A</text><text x="68" y="32" paintOrder="stroke" stroke="#fffdf5" strokeWidth="3">B</text></g>}</>;break;
  case 'mask':content=<><ellipse cx="70" cy="34" rx="31" ry="25" fill="#b2cfaa" stroke="#7ca272" strokeDasharray="3 2"/><path d="M5 52 115 16" stroke="#b89969" strokeWidth="9"/>{after&&<path d="M40 40.5 98 21.5" stroke="#fafafa" strokeWidth="9"/>}</>;break;
  case 'blend':content=<><rect x="12" y="8" width="72" height="39" rx="4" fill="#79b4d2"/><rect x="44" y="24" width="64" height="35" rx="4" fill="#9ac68f" opacity={after?.65:1}/></>;break;
  case 'shape':content=after?<path d="M18 45 45 13 100 23 84 56Z" fill="#97c4de" fillOpacity=".6" stroke="#397dae" strokeWidth="2"/>:<g fill="#397dae"><circle cx="18" cy="45" r="4"/><circle cx="45" cy="13" r="4"/><circle cx="100" cy="23" r="4"/><circle cx="84" cy="56" r="4"/></g>;break;
  case 'cache':content=after?tiles:db;break;
  case 'archive':content=after?<>{file}<rect x="48" y="29" width="29" height="18" fill="#a2cbb5"/><path d="M57 29V47M68 29V47M48 38H77" stroke="#fff"/></>:tiles;break;
  case 'sheet':content=after?sheet:<>{map}<rect x="24" y="10" width="72" height="48" fill="none" stroke="#286fba" strokeDasharray="4 3"/></>;break;
  case 'data':content=after?<>{file}<path d="m89 40 10 10 15-19" fill="none" stroke="#288a63" strokeWidth="3"/></>:db;break;
  case 'history':content=<>{file}{after&&<g><circle cx="91" cy="49" r="12" fill="#e3f6e8" stroke="#39885f"/><path d="m85 49 4 5 8-10" fill="none" stroke="#39885f" strokeWidth="2.5"/></g>}</>;break;
  case 'inspect':content=<>{map}<circle cx="70" cy="31" r="7" fill="none" stroke="#2671bf" strokeWidth="2"/>{after&&<g><rect x="55" y="36" width="57" height="26" rx="3" fill="#fff" stroke="#8195a3"/><path d="M61 43H103M61 49H92M61 55H99" stroke="#8697a1" strokeWidth="2"/></g>}</>;break;
  case 'raster':case 'vector':content=<>{map}{after&&kind==='raster'&&<path d="M0 22H120M0 45H120M40 0V68M80 0V68" stroke="#7b8b8b" strokeDasharray="3 3" strokeOpacity=".6"/>}{!after&&kind==='vector'&&<g fill="#336fbe">{marks}</g>}</>;break;
  case 'point':content=<>{map}{after?<g fill="#b3593f" stroke="#fff" strokeWidth="1.5"><path d="m25 11 7 12H18Z"/><rect x="66" y="27" width="8" height="8"/><circle cx="99" cy="18" r="5"/></g>:marks}</>;break;
  case 'terrain':content=after?<g fill="none" stroke="#97895b"><path d="M0 60Q35 11 65 40T120 6M0 53Q35 3 65 33T120 -1M15 68Q35 28 65 47T120 15M28 68Q42 43 65 54T120 26M46 68Q65 53 83 63T120 42"/><path d="M0 65Q30 28 58 47T120 16V68H0Z" fill="#b5ba8e" opacity=".4"/></g>:map;break;
  case 'legend':content=after?<g fontSize="9" fill="#435863"><rect x="14" y="10" width="19" height="12" rx="2" fill="#a8cb9b"/><path d="M14 35H33" stroke="#b6a48b" strokeWidth="6"/><path d="M14 52H33" stroke="#6eabc7" strokeWidth="3"/><path d="M43 16H100M43 35H90M43 52H94" stroke="#8697a1" strokeWidth="2"/></g>:map;break;
  case 'dash':content=<><path d="M5 53Q42 3 114 23" stroke="#bba78b" strokeWidth="10" fill="none"/><path d="M5 53Q42 3 114 23" stroke={after?'#405b72':'#bba78b'} strokeWidth="3" strokeDasharray={after?'9 5 2 5':undefined} fill="none"/></>;break;
  case 'hatch':content=<><path d="M12 14 92 8 111 47 28 58Z" fill="#a8cb9b" stroke="#7ba977"/>{after&&<svg x="0" y="0" width="120" height="68"><defs><clipPath id="tool-help-hatch"><path d="M12 14 92 8 111 47 28 58Z"/></clipPath></defs><g clipPath="url(#tool-help-hatch)" stroke="#548859" strokeWidth="1.5">{Array.from({length:16},(_,i)=><path key={i} d={`M${i*10-45} 0l50 68`}/>)}</g></svg>}</>;break;
  case 'aggregation':content=after?<path d="M15 14H71V22H102V53H52V60H15Z" fill="#a99c87" stroke="#7c715d" strokeWidth="1.5"/>:<g fill="#a99c87" stroke="#7c715d"><rect x="18" y="15" width="20" height="17"/><rect x="43" y="17" width="25" height="16"/><rect x="72" y="23" width="26" height="18"/><rect x="18" y="36" width="29" height="19"/><rect x="51" y="39" width="21" height="15"/><rect x="77" y="44" width="23" height="12"/></g>;break;
  case 'declutter':content=<>{map}<g fill="#3079a8" stroke="#fff" strokeWidth="1.4">{(after?[[20,18],[62,29],[95,52]]:[[20,18],[27,19],[32,24],[62,29],[69,32],[95,52],[101,49]]).map(([x,y],i)=><circle cx={x} cy={y} r="7" key={i}/>)}</g></>;break;
  case 'raster-tone':content=<g fill={after?'#5e9271':'#a2b3a5'}><rect width="120" height="68"/><path d="M0 10 45 4 54 28 17 42Z" fill={after?'#badb83':'#b0c1a8'}/><path d="M52 0 120 0 120 40 77 28Z" fill={after?'#6d8d45':'#98a48a'}/><path d="M-3 62 120 25" stroke={after?'#e7d2a3':'#c3c4b4'} strokeWidth="6"/></g>;break;
  case 'search':content=<>{map}{after&&<g><path d="M70 17a9 9 0 0 1 9 9c0 6-9 16-9 16s-9-10-9-16a9 9 0 0 1 9-9Z" fill="#3279ba" stroke="#fff" strokeWidth="1.5"/><circle cx="70" cy="26" r="3" fill="#fff"/></g>}</>;break;
  case 'outline':content=<><rect width="120" height="68" fill="#87999a"/><path d="M15 2 100 2 100 62 15 62Z" fill="#53766b"/><path d="M48 54 61 12 75 54Z" fill="#465b52" stroke={after?'#fff':undefined} strokeWidth="3" strokeLinejoin="round"/></>;break;
  case 'color':content=<><path d="M10 10 95 5 111 42 39 61 8 40Z" fill={after?'#95bdd6':'#b0c896'} stroke={after?'#4883a5':'#829c6b'} strokeWidth="1.5"/><path d="M0 54 120 15" stroke="#e1c8a0" strokeWidth="5"/></>;break;
  case 'width':content=<><path d="M7 56 41 22 75 39 113 10" fill="none" stroke="#347ca9" strokeWidth={after?9:2.5} strokeLinejoin="round" strokeLinecap="round"/></>;break;
  case 'radius':content=<>{map}{[[20,18],[62,29],[95,52]].map(([x,y],i)=><circle key={i} cx={x} cy={y} r={after?8:3} fill="#3079a8" stroke="#fff" strokeWidth="1.2"/>)}</>;break;
  case 'label-size':content=<>{map}<text x="60" y="36" textAnchor="middle" fontSize={after?19:9} fontFamily="system-ui" fontWeight="600" fill="#354d55" stroke="#fff" strokeWidth="2.5" paintOrder="stroke">Aa</text></>;break;
  case 'zoom-range':content=<g><rect x="12" y="31" width="96" height="7" rx="3" fill="#c6ccd1"/><rect x={after?46:12} y="31" width={after?48:96} height="7" rx="3" fill="#4b84c2"/><g fill="#526878" fontSize="9"><text x="12" y="53">z0</text><text x="91" y="53">z22</text></g><circle cx="70" cy="34.5" r="5" fill="#f1c96e" stroke="#8f7340"/></g>;break;
  case 'halo':content=<><rect width="120" height="68" fill="#87999a"/><path d="M0 5 80 0 120 31 98 68 13 68Z" fill="#52796a"/><text x="60" y="39" textAnchor="middle" fontSize="21" fontWeight="650" fill="#354d55" stroke={after?'#fff':undefined} strokeWidth="3" paintOrder="stroke">Aa</text></>;break;
  case 'circle':case 'ellipse':case 'rectangle':case 'rotated_rectangle':case 'hexagon':case 'arc':{
   const points:Record<string,number[][]>={circle:[[60,34],[89,34]],ellipse:[[60,34],[100,13]],rectangle:[[20,13],[100,55]],rotated_rectangle:[[21,42],[86,12],[99,36]],hexagon:[[60,34],[90,34]],arc:[[20,51],[60,13],[100,51]]};
   const props={fill:'#a6cde0',fillOpacity:.65,stroke:'#397dae',strokeWidth:2};
   content=after?(kind==='circle'?<circle cx="60" cy="34" r="29" {...props}/>:kind==='ellipse'?<ellipse cx="60" cy="34" rx="40" ry="21" {...props}/>:kind==='rectangle'?<rect x="20" y="13" width="80" height="42" {...props}/>:kind==='rotated_rectangle'?<path d="M21 42 86 12 99 36 34 66Z" {...props}/>:kind==='hexagon'?<path d="M90 34 75 60 45 60 30 34 45 8 75 8Z" {...props}/>:<path d="M20 51Q60 -25 100 51" fill="none" stroke="#397dae" strokeWidth="2.5"/>):<g>{points[kind].map(([x,y],i)=><circle key={i} cx={x} cy={y} r="4" fill="#397dae"/>)}</g>;break;
  }
  case 'class-symbols':case 'compact-signs':case 'monochrome':case 'fallback-symbol':{
   const colors=kind==='monochrome'&&after?['#27373d','#27373d','#27373d']:['#c65e49','#457fae','#428c62'];
   const detailed=<g>{[24,60,96].map((x,i)=><g key={x} transform={'translate('+x+' 34)'} fill={colors[i]} stroke="#fff" strokeWidth="1.5"><rect x="-12" y="-12" width="24" height="24" rx="5"/><path d={i===0?'M-8 0H8M0 -8V8':i===1?'M-8 -3H8M-5 -3V8M5 -3V8M-9 8H9':'M-8 6 0 -7 8 6Z'} fill="none" stroke="#fff" strokeWidth="2"/></g>)}</g>;
   const simple=<g fill="#27373d"><circle cx="24" cy="34" r="7"/><rect x="53" y="27" width="14" height="14"/><path d="M96 25 105 41H87Z"/></g>;
   content=kind==='class-symbols'?(after?detailed:<g fill="#53676b"><circle cx="24" cy="34" r="6"/><circle cx="60" cy="34" r="6"/><circle cx="96" cy="34" r="6"/></g>):kind==='compact-signs'?(after?simple:detailed):kind==='monochrome'?detailed:<><g fill="#457fae"><circle cx="24" cy="34" r="10"/><rect x="50" y="24" width="20" height="20" rx="4"/></g>{after?<path d="M96 24 106 34 96 44 86 34Z" fill="#62747b"/>:<circle cx="96" cy="34" r="10" stroke="#8c979b" strokeDasharray="3 3" fill="none"/>}</>;break;
  }
  case 'outline-width':content=<><path d="M0 9 120 48M0 56 120 15" stroke="#829b87" strokeWidth="15"/><circle cx="60" cy="34" r="12" stroke="#fff" strokeWidth={after?7:2} fill="#303f49"/></>;break;
  case 'symbol-rotate':content=<g transform={after?'rotate(45 60 34)':undefined}><rect x="43" y="17" width="34" height="34" rx="4" fill="#457fae"/><path d="M60 22 70 42H50Z" fill="white"/></g>;break;
  case 'line-levels':content=<g fill="none"><path d="M12 34H108" stroke="#7996a7" strokeWidth="9"/><path d="M60 4V64" stroke={after?'#fff':'#7996a7'} strokeWidth={after?14:9}/>{after&&<path d="M60 4V64" stroke="#b48549" strokeWidth="8"/>}</g>;break;
  case 'road-style':content=<g fill="none"><path d="M7 17H113" stroke={after?'#bd864c':'#7996a7'} strokeWidth={after?10:4}/><path d="M7 34H113" stroke={after?'#e7b66b':'#7996a7'} strokeWidth={after?6:4}/><path d="M7 51H113" stroke={after?'#7996a7':'#7996a7'} strokeWidth={after?3:4}/></g>;break;
  case 'line-cap':content=<path d="M25 34H95" stroke="#6684a0" strokeWidth="17" strokeLinecap={after?'round':'butt'}/>;break;
  case 'line-join':content=<path d="M15 54 60 17 105 54" stroke="#6684a0" strokeWidth="15" strokeLinejoin={after?'round':'miter'} fill="none"/>;break;
  case 'point-anchor':content=<><g transform={'translate(60 '+(after?20:34)+')'}><rect x="-12" y="-13" width="24" height="27" rx="5" fill="#457fae"/><path d="M-5 0H5M0 -5V5" stroke="white" strokeWidth="2"/></g><circle cx="60" cy="34" r="3" fill="#d55c37" stroke="#fff"/></>;break;
  case 'label-font':content=<text x="60" y="41" textAnchor="middle" fill="#344753" fontSize="22" fontFamily={after?'Georgia,serif':'system-ui,sans-serif'} fontWeight={after?700:400}>Aa</text>;break;
  case 'label-suffix':content=<text x="60" y="40" textAnchor="middle" fill="#344753" fontSize="19">{after?'120 m':'120'}</text>;break;
  case 'label-placement':content=<><path d="M7 55 113 12" stroke="#d3ac69" strokeWidth="7"/><circle cx="35" cy="27" r="5" fill="#457fae"/><text x={after?60:43} y={after?26:24} transform={after?'rotate(-22 60 26)':undefined} fill="#344753" fontSize="15">Aa</text></>;break;
  case 'label-lines':content=<g fill="#445763" fontSize="12" textAnchor="middle"><text x="60" y={after?28:38}>Aa</text>{after&&<text x="60" y="44">12</text>}</g>;break;
  case 'label-background':content=<><path d="M0 25 120 43M0 48 120 13" stroke="#829b87" strokeWidth="16"/>{after&&<rect x="35" y="20" width="50" height="28" rx="4" fill="#fff"/>}<text x="60" y="40" textAnchor="middle" fill="#344753" fontSize="16">Aa</text></>;break;
  case 'label-offset':content=<><circle cx="38" cy="42" r="5" fill="#457fae"/>{after&&<path d="M42 38 60 17" stroke="#6b8793" strokeDasharray="3 2"/>}<text x={after?63:48} y={after?19:46} fill="#344753" fontSize="16">Aa</text></>;break;
  case 'label-rotate':content=<text x="60" y="40" transform={after?'rotate(-30 60 34)':undefined} textAnchor="middle" fill="#344753" fontSize="21">Aa</text>;break;
  case 'label-repeat':content=<><path d="M0 46Q60 15 120 46" fill="none" stroke="#d3ac69" strokeWidth="8"/><g fill="#344753" fontSize="10" textAnchor="middle">{(after?[18,60,102]:[60]).map(x=><text key={x} x={x} y={x===60?24:33}>Aa</text>)}</g></>;break;
  case 'theme':content=<g fill={after?'#243546':'#f8fafc'} stroke={after?'#607485':'#98a9b5'}><rect x="13" y="8" width="94" height="53" rx="4"/><rect x="19" y="14" width="25" height="41" rx="3"/><rect x="50" y="14" width="51" height="8" rx="2"/><rect x="50" y="27" width="51" height="28" rx="2" fill="#adc7a3"/></g>;break;
  case 'settings':content=<g stroke="#64879e" strokeWidth="2"><path d="M20 17H100M20 34H100M20 51H100"/><g fill={after?'#397fae':'#d7e2e8'}><circle cx={after?78:39} cy="17" r="6"/><circle cx={after?64:91} cy="34" r="6"/><circle cx={after?85:29} cy="51" r="6"/></g></g>;break;
  default:content=<><path d="M11 8H55V29H11ZM62 8H109V29H62ZM11 36H55V59H11ZM62 36H109V59H62Z" fill={after?'#b8d5a5':'#d3d8d1'} stroke="#819286"/>{after&&<path d="M62 8H109V29H62Z" fill="#a4cce1" stroke="#7197af"/>}</>;
 }
 return <svg viewBox="0 0 120 68" className="tool-help-diagram" aria-hidden="true"><rect width="120" height="68" fill="#edf0e9"/>{content}</svg>;
}
const selector='[data-tool-help]';
const target=(value:EventTarget|null)=>value instanceof Element?value.closest<HTMLElement>(selector):null;
const supported=(el:HTMLElement|null)=>el&&helpFor(el.dataset.toolHelp)?el:null;
const cardId='studio-contextual-tool-help';
export function ToolHelp(){
 const {t,language}=useTranslation();const [mode,setMode]=useState(false),[active,setActive]=useState<HTMLElement|null>(null),[position,setPosition]=useState({left:-1000,top:-1000});
 const card=useRef<HTMLDivElement>(null),current=useRef<HTMLElement|null>(null),pending=useRef<ReturnType<typeof setTimeout>|null>(null),leave=useRef<ReturnType<typeof setTimeout>|null>(null),pinned=useRef(false),modeRef=useRef(false),suppressed=useRef<HTMLElement|null>(null),titleRestore=useRef<{el:HTMLElement;title:string}|null>(null);
 const pendingHover=useRef<{el:HTMLElement;x:number;y:number}|null>(null);
 const entry=helpFor(active?.dataset.toolHelp),lang=language==='en'?1:0;
 function cancelPending(){if(pending.current)clearTimeout(pending.current);pending.current=null;pendingHover.current=null;}
 function cancelTimers(){cancelPending();if(leave.current)clearTimeout(leave.current);leave.current=null;}
 function restoreTitle(){const old=titleRestore.current;titleRestore.current=null;if(old&&old.el.isConnected&&!old.el.hasAttribute('title'))old.el.setAttribute('title',old.title);}
 function hide(){cancelTimers();pinned.current=false;current.current=null;restoreTitle();setActive(null);}
 function show(el:HTMLElement,pin=false){cancelTimers();if(!el.isConnected||!helpFor(el.dataset.toolHelp))return;if(current.current===el){pinned.current=pin||pinned.current;return;}restoreTitle();const titled=el.hasAttribute('title')?el:el.querySelector<HTMLElement>('[title]');const title=titled?.getAttribute('title');if(titled&&title){titleRestore.current={el:titled,title};titled.removeAttribute('title');}current.current=el;pinned.current=pin;setPosition({left:-1000,top:-1000});setActive(el);}
 function hoverOwnsPointer(hover:{el:HTMLElement;x:number;y:number}){return hover.el.isConnected&&supported(target(document.elementFromPoint(hover.x,hover.y)))===hover.el;}
 function scheduleHover(el:HTMLElement,x:number,y:number){cancelTimers();pendingHover.current={el,x,y};pending.current=setTimeout(()=>{const hover=pendingHover.current;if(hover&&hoverOwnsPointer(hover))show(hover.el);else cancelPending();},680);}
 function toggleMode(){const next=!modeRef.current;hide();modeRef.current=next;setMode(next);}
 useEffect(()=>{
  const over=(e:PointerEvent)=>{if(e.pointerType==='touch'||modeRef.current)return;const el=supported(target(e.target));if(el!==suppressed.current)suppressed.current=null;if(!el||el===suppressed.current||target(e.relatedTarget)===el)return;if(el===current.current){if(leave.current)clearTimeout(leave.current);return;}scheduleHover(el,e.clientX,e.clientY);};
  const move=(e:PointerEvent)=>{if(pendingHover.current&&e.pointerType!=='touch'){pendingHover.current.x=e.clientX;pendingHover.current.y=e.clientY;}};
  const out=(e:PointerEvent)=>{const el=supported(target(e.target));if(!el||target(e.relatedTarget)===el)return;if(suppressed.current===el)suppressed.current=null;cancelPending();if(pinned.current||current.current!==el||card.current?.contains(e.relatedTarget as Node))return;leave.current=setTimeout(()=>hide(),220);};
  const focus=(e:FocusEvent)=>{const el=supported(target(e.target));if(el!==suppressed.current)suppressed.current=null;if(!el||el===suppressed.current||!(e.target instanceof HTMLElement&&e.target.matches(':focus-visible'))||modeRef.current)return;cancelTimers();pending.current=setTimeout(()=>show(el),420);};
  const blur=(e:FocusEvent)=>{if(target(e.target)===suppressed.current)suppressed.current=null;if(target(e.target)===current.current&&!pinned.current)hide();else if(pending.current)cancelPending();};
  const down=(e:PointerEvent)=>{if(card.current?.contains(e.target as Node)||e.target instanceof Element&&e.target.closest('[data-help-toggle]'))return;const el=supported(target(e.target));if(modeRef.current&&el){e.preventDefault();e.stopPropagation();show(el,true);return;}hide();};
  const click=(e:MouseEvent)=>{if(!modeRef.current)return;const el=supported(target(e.target));if(el){e.preventDefault();e.stopImmediatePropagation();show(el,true);}};
  const key=(e:KeyboardEvent)=>{
   // Activation of a real control must never leave a pending tooltip to steal
   // Escape from the SDK dropdown, dialog or other interactive popup it opens.
   if(!modeRef.current&&(e.key==='Enter'||e.key===' ')&&(current.current||pending.current)){hide();return;}
   if(e.key!=='Escape'||(!current.current&&!modeRef.current&&!pending.current))return;
   if(!modeRef.current&&document.querySelector('[popover][data-open]')){hide();return;}
   e.preventDefault();e.stopImmediatePropagation();suppressed.current=current.current;hide();if(modeRef.current){modeRef.current=false;setMode(false);}
  };
  const scroll=(e:Event)=>{
   if(card.current?.contains(e.target as Node))return;
   const hover=pendingHover.current;
   // Native scroll notifications can arrive after pointerover (including
   // scrolling a nested inspector to a newly revealed control). Dismiss an
   // open card, but re-arm a pending hover only while the same row still
   // owns the real pointer. Never show a displaced/covered control.
   hide();
   if(hover&&hoverOwnsPointer(hover))scheduleHover(hover.el,hover.x,hover.y);
  };
  const resize=()=>hide();
  document.addEventListener('pointerover',over);document.addEventListener('pointermove',move);document.addEventListener('pointerout',out);document.addEventListener('focusin',focus);document.addEventListener('focusout',blur);document.addEventListener('pointerdown',down,true);document.addEventListener('click',click,true);document.addEventListener('keydown',key,true);document.addEventListener('scroll',scroll,true);window.addEventListener('resize',resize);
  return()=>{cancelTimers();restoreTitle();document.removeEventListener('pointerover',over);document.removeEventListener('pointermove',move);document.removeEventListener('pointerout',out);document.removeEventListener('focusin',focus);document.removeEventListener('focusout',blur);document.removeEventListener('pointerdown',down,true);document.removeEventListener('click',click,true);document.removeEventListener('keydown',key,true);document.removeEventListener('scroll',scroll,true);window.removeEventListener('resize',resize);};
 },[]);
 useLayoutEffect(()=>{if(!active||!entry||!card.current)return;const el=card.current;const described=active.matches('button,input,select,textarea,summary,a,[tabindex],[role=checkbox],[role=switch],[role=slider],[role=combobox]')?active:active.querySelector<HTMLElement>('button,input,select,textarea,summary,a,[tabindex],[role=checkbox],[role=switch],[role=slider],[role=combobox]')??active;const previous=described.getAttribute('aria-describedby');described.setAttribute('aria-describedby',[previous,cardId].filter(Boolean).join(' '));const positionCard=()=>{if(!active.isConnected||!active.getClientRects().length){hide();return;}const r=active.getBoundingClientRect(),b=el.getBoundingClientRect();setPosition(helpPosition(r,b.width,b.height,window.innerWidth,window.innerHeight));};positionCard();const observer=new MutationObserver(()=>{if(!active.isConnected)hide();});observer.observe(document.body,{childList:true,subtree:true});return()=>{observer.disconnect();if(described.getAttribute('aria-describedby')===[previous,cardId].filter(Boolean).join(' ')){if(previous)described.setAttribute('aria-describedby',previous);else described.removeAttribute('aria-describedby');}};},[active,entry,language]);
 const disabled=active?.matches(':disabled,[aria-disabled="true"]')||!!active?.querySelector(':disabled,[aria-disabled="true"]');
 const portal=active&&entry?createPortal(<div ref={card} role="tooltip" id={cardId} className="tool-help-card" style={position} onPointerEnter={()=>{if(leave.current)clearTimeout(leave.current);leave.current=null;}} onPointerLeave={e=>{if(!pinned.current&&target(e.relatedTarget)!==current.current)hide();}}><strong className="tool-help-title">{entry.title[lang]}</strong><p>{entry.description[lang]}</p><div className="tool-help-example" aria-label={t('Схематический пример')}><figure><Diagram kind={entry.visual} after={false}/><figcaption><b>{t('До применения')}</b><span>{entry.before[lang]}</span></figcaption></figure><span className="tool-help-arrow" aria-hidden="true">→</span><figure><Diagram kind={entry.visual} after/><figcaption><b>{t('После применения')}</b><span>{entry.after[lang]}</span></figcaption></figure></div>{disabled&&<small className="tool-help-disabled">{titleRestore.current?.title&&titleRestore.current.title!==entry.title[lang]?titleRestore.current.title:t('Инструмент сейчас недоступен.')}</small>}</div>,active.closest('dialog[open]')??document.body):null;
 return <><button type="button" className="icon-btn tool-help-toggle" data-help-toggle="" aria-pressed={mode} aria-label={t('Контекстная помощь')} title={t('Режим подсказок: выберите инструмент')} onClick={toggleMode}><CircleHelp size={18}/></button>{mode&&!active&&<span className="tool-help-mode-status" role="status">{t('Режим подсказок: выберите инструмент')}</span>}{portal}</>;
}

