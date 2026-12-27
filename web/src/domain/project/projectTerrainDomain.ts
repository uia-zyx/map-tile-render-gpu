import {fromLonLat} from 'ol/proj';
import type {AssetRef,UploadedAsset} from './projectEditDomain';
import {defaultStyle,flatNodes,newNodeId,suggestedSourceId,isDemPath} from './projectEditDomain';
import type {BlendMode,HillshadeSettings,HomeView,ProjectDraft,ProjectNode,Style} from '../types';
import {validHillshadeSettings} from '../style/hillshadeDomain';
export type DemAsset=AssetRef&{created:boolean;metadata:{kind:'dem';width:number;height:number;bands:1;bounds_wgs84:number[];target_epsg:number;units:'metres';min_elevation:number;max_elevation:number}};
export type TerrainAssets={dem:AssetRef;color?:UploadedAsset;contours?:UploadedAsset};
export type TerrainOptions={shade:boolean;shadeSettings:HillshadeSettings;shadeBlend:BlendMode;shadeOpacity:number;under:boolean;labels:boolean;titles:{group:string;color:string;shade:string;contours:string}};
export {isDemPath};
export function terrainHome(bounds:number[]|undefined):HomeView|undefined{
 if(!bounds||bounds.length!==4||bounds.some(v=>!Number.isFinite(v)))return;
 const [west,south,east,north]=bounds;if(west>=east||south>=north||west< -180||east>180||south< -85.05112878||north>85.05112878)return;
 const low=fromLonLat([west,south]),high=fromLonLat([east,north]),span=Math.max(high[0]-low[0],high[1]-low[1]);if(!Number.isFinite(span)||span<=0)return;
 return {lon:(west+east)/2,lat:(south+north)/2,zoom:Math.max(0,Math.min(22,Math.floor(Math.log2(40075016.68557849/span))))};
}
export function terrainDraft(project:ProjectDraft,assets:TerrainAssets,options:TerrainOptions):ProjectDraft{
 if(!isDemPath(assets.dem.path))throw Error('Нужна проверенная ЦМР проекта.');
 if(assets.color&&(!assets.color.path.startsWith('images/uploads/')||assets.color.metadata.kind!=='raster'))throw Error('Неверный результат цветного рельефа.');
 if(assets.contours&&(!assets.contours.path.startsWith('data/uploads/')||assets.contours.metadata.kind!=='vector'))throw Error('Неверный результат горизонталей.');
 if(options.shade&&(!validHillshadeSettings(options.shadeSettings)||!['normal','multiply','soft-light'].includes(options.shadeBlend)||!Number.isFinite(options.shadeOpacity)||options.shadeOpacity<0||options.shadeOpacity>1))throw Error('Проверьте параметры освещения.');
 const sources=[...project.sources],nodes=[...project.nodes],children:ProjectNode[]=[];
 const source=(asset:AssetRef):string=>{const found=sources.find(s=>s.kind==='asset'&&s.path===asset.path);if(found)return found.id;const id=suggestedSourceId(asset.path,sources);sources.push({kind:'asset',id,path:asset.path});return id;};
 const add=(asset:AssetRef,title:string,style:Style,extra:Partial<Extract<ProjectNode,{kind:'layer'}>>={})=>{const id=newNodeId([...nodes,...children]);children.push({kind:'layer',id,title,source_id:source(asset),style,visible:true,opacity:1,blend_mode:'normal',min_zoom:0,max_zoom:22,...extra});};
 if(assets.color)add(assets.color,options.titles.color,defaultStyle());
 if(options.shade)add(assets.dem,options.titles.shade,defaultStyle(),{hillshade:{...options.shadeSettings,blend:'grayscale'},opacity:options.shadeOpacity,blend_mode:options.shadeBlend});
 if(assets.contours)add(assets.contours,options.titles.contours,{...defaultStyle(),fill:[0,0,0,0],point:[0,0,0,0],stroke:[.48,.29,.15,.86],width:.85,radius:0,...(options.labels?{label:{field:'ELEV',size:11,color:[.40,.23,.12,1],halo:[1,1,1,.96],halo_width:1.5,placement:'line',suffix:'',repeat_distance:200,min_zoom:11,max_zoom:22}}:{})});
 if(!children.length||sources.length>128||flatNodes(nodes).length+children.length+1>128)throw Error('Лимит слоёв или источников проекта.');
 const group:ProjectNode={kind:'group',id:newNodeId([...nodes,...children],'group'),title:options.titles.group,children};
 return {...project,sources,nodes:options.under?[group,...nodes]:[...nodes,group]};
}
