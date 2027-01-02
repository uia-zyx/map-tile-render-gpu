import {attachOnlineImagery,onlineImageryCredit} from '../domain/project/onlineImagery';
import {ObliqueControls,defaultObliqueCamera} from "../components/map/ObliqueControls";
import {liveSourceZoomLimit} from '../components/map/liveSceneSource';
const LiveScene=lazy(()=>import("../components/map/LiveScene"));
import {StudioButton,StudioCard,StudioSelect,StudioCheck,StudioActionMenu} from "../components/layout/StudioGlassControls";
import {StudioGlass} from "../components/layout/StudioGlass";
import {ToolHelp} from "../components/layout/ToolHelp";
import {useTranslation,translateIssue} from "../i18n";
import {lazy,Suspense,useCallback,useEffect,useLayoutEffect,useMemo,useRef,useState,type CSSProperties} from 'react';
import {Activity,BookOpen,Database,Layers3,Map,PanelRightOpen,Sun,Moon,Download,Palette,RefreshCw,X,Box,Mountain,Save,Settings2,Filter,ScanSearch,History,PenLine,Lock,BookMarked,SlidersHorizontal} from 'lucide-react';
import type {Bounds,Catalog,Health,HomeView,Layer,Renderer,Style,Template,ProjectDraft,ActiveProject,DrawingGeometry,DrawingSource} from '../domain/types';
import {getJson,optionalJson,putJson,postJson} from '../api/client';
import {useTegolaPreparation} from "../components/data/useTegolaPreparation";
import {TegolaPlanDetails,tegolaReasonLabels} from "../components/data/TegolaPlanDetails";
import type {TegolaIssue} from "../components/data/useTegolaPreparation";
import type {StyleSpecification} from "maplibre-gl";
import {ProjectPicker} from '../components/data/ProjectPicker';
import type {ActiveInputs,AssetRef} from '../domain/project/projectEditDomain';
import {ProjectStructureEditor,type StructureIntent} from '../components/data/ProjectStructureEditor';
import {StoreExplorer,type StoreNavigation} from '../components/data/StoreExplorer';
import {mergeProjectLayers,projectTree,projectOrder,moveProjectLayer,projectMetadataRef,declaredDrawingLayers} from '../domain/project/projectDomain';
import {moveNodeRelative,queryGroupTreeError,flatNodes,duplicateNode,removeNode,type NodeDrop} from '../domain/project/projectEditDomain';
import type {ProjectNode} from '../domain/types';
import {kindLabel,normalizeLayers,readTemplates,saveTemplates,topoStyle,mergeBasicStyle} from '../domain';
import {MapCanvas,type MapApi} from '../components/map/MapCanvas';
import {aggregateVectorStyle} from '../domain/render/aggregateVectorStyle';

import {DrawingToolbar} from '../components/map/DrawingToolbar';
import type {DrawingTool} from '../domain/map/drawingShapes';
import {ObjectInspector,useObjectInspector} from '../components/map/ObjectInspector';
import {RenderDiagnostics} from '../components/map/RenderDiagnostics';
import {diagnosticsFor,mergeDiagnosticBatch,newDiagnosticGeneration,summarizeDiagnostics,type DiagnosticBatch,type DiagnosticGeneration,type DiagnosticUpdate,type DiagnosticReport} from '../domain/render/renderDiagnosticsDomain';
import {CompositionOptions} from "../components/styles/CompositionOptions";
import {LayerTree} from '../components/map/LayerTree';
import {StyleEditor} from '../components/styles/StyleEditor';
import {ProjectStyleLibrary,SharedStyleControl} from '../components/styles/ProjectStyleLibrary';
import {projectLeaf,sharedStyle,updateSharedStyle,disconnectLayerStyle} from '../domain/style/linkedStyleDomain';
import {applyProjectProposals,type ProjectProposal} from '../domain/project/projectAiDomain';
import type {TerrainPreview,ContourPreview} from '../domain/map/terrainPreviewDomain';
import {SharedCompositeControls} from '../components/map/SharedCompositeControls';
import {sharedSelection} from '../domain/render/sharedComposite';
import {metatileReason,type MetaSpan,type MetaCapabilities,type WmsWorkerCapabilities} from '../domain/render/metatileDomain';
import {type MapMode,vectorPreviewPlan} from '../domain/render/vectorPreviewDomain';
import {DockToggle,DockSeparator,useWorkspaceDocks,useDrawerFocus,ZoomRange} from '../components/layout/WorkspaceDocks';
import {readGuideGoal,type GuideGoal,type GuideTarget} from '../domain/ui/guideDomain';
const AssistantPanel=lazy(()=>import('../components/ai/AssistantPanel').then(m=>({default:m.AssistantPanel})));
// Workspace panels and optional dialogs are not needed for the initial map.
// Local Suspense boundaries keep the map, focus and unsaved draft mounted.
const ProjectHistory=lazy(()=>import('../components/data/ProjectHistory').then(m=>({default:m.ProjectHistory})));
const TegolaCachePanel=lazy(()=>import('../components/data/TegolaCachePanel').then(m=>({default:m.TegolaCachePanel})));
const VectorSnapshotPanel=lazy(()=>import('../components/data/VectorSnapshotPanel').then(m=>({default:m.VectorSnapshotPanel})));
const MbtilesExportPanel=lazy(()=>import('../components/data/MbtilesExportPanel').then(m=>({default:m.MbtilesExportPanel})));
const OnlineDataCatalog=lazy(()=>import('../components/data/OnlineDataCatalog').then(m=>({default:m.OnlineDataCatalog})));
const ConnectionsPanel=lazy(()=>import('../components/data/ConnectionsPanel').then(m=>({default:m.ConnectionsPanel})));
const SearchSettings=lazy(()=>import('../components/data/SearchSettings').then(m=>({default:m.SearchSettings})));
const ExportPanel=lazy(()=>import('../components/export/ExportPanel').then(m=>({default:m.ExportPanel})));
const TerrainPanel=lazy(()=>import('../components/map/TerrainPanel').then(m=>({default:m.TerrainPanel})));
const LegendPanel=lazy(()=>import('../components/map/LegendPanel').then(m=>({default:m.LegendPanel})));
const StudioGuide=lazy(()=>import('../components/layout/StudioGuide').then(m=>({default:m.StudioGuide})));
const MetadataPanel=lazy(()=>import('../components/data/MetadataPanel').then(m=>({default:m.MetadataPanel})));
function DeferredStatus({hidden=false}:{hidden?:boolean}){const {t}=useTranslation();return <span role="status" className={hidden?'studio-visually-hidden':'small muted'}>{t('Загрузка…')}</span>;}

const DEFAULT_HOME:HomeView={lon:0,lat:0,zoom:2};
const isHome=(h:HomeView|null|undefined):h is HomeView=>!!h&&Number.isFinite(h.lon)&&Math.abs(h.lon)<=180&&Number.isFinite(h.lat)&&Math.abs(h.lat)<=85.05112878&&Number.isInteger(h.zoom)&&h.zoom>=0&&h.zoom<=22;
type Drawer='layers'|'inspector'|null;
type Workspace='settings'|'data'|'map'|'export';
type SourcePick={kind:'catalog'|'configured'|'asset';choice:string;table?:string;asset?:AssetRef};
const readWorkspace=():Workspace=>{const value=new URLSearchParams(location.search).get('workspace');return value==='atlas'||value==='export'?'export':value==='data'||value==='settings'?value:'map';};
function storedTheme(){try{return localStorage.getItem('map-tile-gpu.theme')||'system';}catch{return 'system';}}
export function App(){
 const {t}=useTranslation();
 const getScope=()=>{const v=new URLSearchParams(location.search).get('project')??'';return /^[A-Za-z0-9_-]{1,80}$/.test(v)&&v!=='status'?v:'';};
 const [scope,setScope]=useState(getScope);
 const [defaultPending,setDefaultPending]=useState(()=>!new URLSearchParams(location.search).has('project'));
 useEffect(()=>{const onPop=()=>{setScope(getScope());setDefaultPending(false);};window.addEventListener('popstate',onPop);return()=>window.removeEventListener('popstate',onPop);},[]);
 useEffect(()=>{
  if(!defaultPending)return;
  const ctrl=new AbortController();let alive=true;
  const timer=setTimeout(()=>{if(alive){ctrl.abort();setDefaultPending(false);}},5000);
  optionalJson<{enabled:boolean;default_project?:string;projects?:{id:string}[]}>('/api/projects',ctrl.signal).then(result=>{
   if(!alive||ctrl.signal.aborted)return;
   const id=result?.default_project;
   if(!new URLSearchParams(location.search).has('project')&&result?.enabled===true&&typeof id==='string'&&/^[A-Za-z0-9_-]{1,80}$/.test(id)&&id!=='status'&&result.projects?.some(p=>p.id===id)){
    const url=new URL(location.href);url.searchParams.set('project',id);history.replaceState(null,'',url);setScope(id);
   }
  }).catch(()=>{}).finally(()=>{if(alive){clearTimeout(timer);setDefaultPending(false);}});
  return()=>{alive=false;ctrl.abort();clearTimeout(timer);};
 },[defaultPending]);
 // Explicit server-map selection persists as project= (not an absent query).
 function choose(id:string){const url=new URL(location.href);url.searchParams.set('project',id);history.pushState(null,'',url);setDefaultPending(false);setScope(id);}
 if(defaultPending)return <main className="maplibre-blocked" role="status">{t('Загружаем проекты…')}</main>;
 return <Studio key={scope?'project:'+scope:'legacy-demo'} scope={scope} onScope={choose}/>;
}
function Studio({scope,onScope}:{scope:string;onScope:(id:string)=>void}){
 const {t,language,setLanguage}=useTranslation();
 const prefix=scope?'/api/projects/'+encodeURIComponent(scope):'';
 const [project,setProject]=useState<ProjectDraft|null>(null),[saving,setSaving]=useState(false),[projectNotice,setProjectNotice]=useState(''),[structure,setStructure]=useState<StructureIntent|null>(null),[assistantOpen,setAssistantOpen]=useState(false),[workspace,setWorkspace]=useState<Workspace>(readWorkspace),[mapDirty,setMapDirty]=useState(false),[dataDirty,setDataDirty]=useState(false),[styleDirty,setStyleDirty]=useState(false),[dataRevision,setDataRevision]=useState(0),[draftTree,setDraftTree]=useState<ProjectNode[]|null>(null),[diagnosticLayer,setDiagnosticLayer]=useState('');
 const [revision,setRevision]=useState<string|null>(null),[historyOpen,setHistoryOpen]=useState(false);
 const [partialPreview,setPartialPreview]=useState<{revision:string;binding:string;issues:TegolaIssue[]}|null>(null);
 const [draftTitle,setDraftTitle]=useState<string|null>(null),[settingsInputs,setSettingsInputs]=useState<ActiveInputs|null>(null),[settingsInputsError,setSettingsInputsError]=useState(false),[settingsRetry,setSettingsRetry]=useState(0),[sourcePick,setSourcePick]=useState<SourcePick|null>(null),[mapExport,setMapExport]=useState(false),[configuredSearch,setConfiguredSearch]=useState(''),[configuredPage,setConfiguredPage]=useState(0),[configuredStorage,setConfiguredStorage]=useState('all');
 const [drawing,setDrawing]=useState(false),[drawTool,setDrawTool]=useState<DrawingTool>('free'),[pendingDraw,setPendingDraw]=useState<{geometry:unknown;name:string;note:string}|null>(null),[drawName,setDrawName]=useState(''),[drawNote,setDrawNote]=useState(''),[drawStatus,setDrawStatus]=useState('');
 const assistantDialog=useRef<HTMLDialogElement>(null),toolDialog=useRef<HTMLDialogElement>(null),guideButton=useRef<HTMLButtonElement>(null),leftDock=useRef<HTMLDivElement>(null),rightDock=useRef<HTMLDivElement>(null);
 const [templateRequest,setTemplateRequest]=useState<{id:string;token:number}|null>(null);
 const [styleLibraryOpen,setStyleLibraryOpen]=useState(false),[sharedEdit,setSharedEdit]=useState<string|null>(null),[draftResources,setDraftResources]=useState<Pick<ProjectDraft,'style_library'|'palettes'>|null>(null);
 const [guide,setGuide]=useState<GuideGoal|null>(()=>readGuideGoal(location.search));
 const acceptedLocation=useRef(location.href),storeNavigation=useRef<StoreNavigation|null>(null);
 useEffect(()=>{const dialog=assistantDialog.current;if(assistantOpen&&dialog&&!dialog.open)dialog.showModal();return()=>{if(dialog?.open)dialog.close()}},[assistantOpen]);

 const [layers,setLayers]=useState<Layer[]>([]),[health,setHealth]=useState<Health|null>(null),[catalog,setCatalog]=useState<Catalog|null>(null),[healthError,setHealthError]=useState(''),[loadError,setLoadError]=useState(''),[loading,setLoading]=useState(true),[renderer,setRenderer]=useState<Renderer>('auto'),[paper,setPaper]=useState(false),[selected,setSelected]=useState<string|null>(null),[mapTool,setMapTool]=useState<'terrain'|'legend'|null>(null),[drawer,setDrawer]=useState<Drawer>(null),[theme,setTheme]=useState(storedTheme),[home,setHome]=useState(DEFAULT_HOME),[zoom,setZoom]=useState(DEFAULT_HOME.zoom),[bounds,setBounds]=useState<Bounds|null>(null),[selecting,setSelecting]=useState(false),[refreshEpoch,setRefreshEpoch]=useState(0),[templates,setTemplates]=useState(()=>readTemplates(scope));
 const docks=useWorkspaceDocks();useDrawerFocus(drawer,docks.mobile,leftDock,rightDock,()=>setDrawer(null));
 const [terrainPreview,setTerrainPreview]=useState<TerrainPreview|null>(null),[terrainOpacity,setTerrainOpacity]=useState(.85),[contours,setContours]=useState<ContourPreview|null>(null);
 const [metaSpan,setMetaSpan]=useState<MetaSpan>(1),[metaCaps,setMetaCaps]=useState<MetaCapabilities|null>(null),[wmsWorkers,setWmsWorkers]=useState<WmsWorkerCapabilities['tile_workers']>(undefined);
 useEffect(()=>{const ctrl=new AbortController();void optionalJson<MetaCapabilities>(prefix+'/metatiles/capabilities',ctrl.signal).then(v=>{if(!ctrl.signal.aborted)setMetaCaps(v);}).catch(()=>{});void optionalJson<WmsWorkerCapabilities>(prefix+'/wms/capabilities',ctrl.signal).then(v=>{if(!ctrl.signal.aborted)setWmsWorkers(v?.tile_workers);}).catch(()=>{});return()=>ctrl.abort();},[prefix]);
 const [mapMode,setMapMode]=useState<MapMode>('single'),[outputMode,setOutputMode]=useState<'png'|'pbf'|'3d'>('png'),[obliqueCamera,setObliqueCamera]=useState(defaultObliqueCamera),[live3d,setLive3d]=useState(false),[liveView,setLiveView]=useState<HomeView>({lon:0,lat:0,zoom:14}),[sharedBuffer,setSharedBuffer]=useState(4),[sharedPriorities,setSharedPriorities]=useState<Record<string,number>>({});
 useEffect(()=>{const dialog=toolDialog.current;if(mapTool&&dialog&&!dialog.open)dialog.showModal();return()=>{if(dialog?.open)dialog.close();};},[mapTool]);
 const partialBinding=partialPreview&&partialPreview.revision===revision&&!mapDirty&&!dataDirty&&!styleDirty&&health?.public_viewer!==true?partialPreview.binding:undefined;
 const aggregateActive=workspace==='map'&&outputMode==='pbf'&&!partialBinding;
 const [renderCamera,setRenderCamera]=useState(obliqueCamera);
 useEffect(()=>{const handle=window.setTimeout(()=>setRenderCamera(obliqueCamera),140);return()=>window.clearTimeout(handle)},[obliqueCamera]);
 const obliqueActive=workspace==='map'&&outputMode==='3d'&&!partialBinding&&health?.oblique3d===true;
 const sharedEnabled=mapMode==='single'||!!partialBinding;
 const legacyAggregateEnabled=health?.style_features?.aggregate_vector_mvt===true&&!healthError,attribution=health?.attribution??undefined;
 const legacyAggregatePlan=useMemo(()=>aggregateVectorStyle(layers,legacyAggregateEnabled,prefix,location.origin,(revision??'server')+':'+refreshEpoch,attribution,paper),[layers,legacyAggregateEnabled,attribution,prefix,revision,refreshEpoch,paper,language]);
 const vectorEnabled=health?.style_features?.vector_mvt===true&&!healthError;
 const vectorBadges=useMemo(()=>mapMode==='vector'&&!vectorPreviewPlan(layers,vectorEnabled,zoom).reason,[mapMode,layers,vectorEnabled,zoom]);
 const previewLimit=health?.style_features?.composite_preview===true?health.style_features.max_composite_layers:undefined;
 const sharedSupported=health?.style_features?.shared_overlap===true,maxShared=health?.style_features?.max_shared_layers;
 // A tile receipt only changes its diagnostic panel, not the composite source.
 const selection=useMemo(()=>sharedEnabled&&sharedSupported?sharedSelection(layers,sharedPriorities,sharedBuffer,maxShared,previewLimit):{config:null,reason:t("Сервер не подтвердил поддержку единого PNG.")},[sharedEnabled,sharedSupported,layers,sharedPriorities,sharedBuffer,maxShared,previewLimit,language]);
 const shared=selection.config;
 const metaProblem=sharedEnabled&&!partialBinding?metatileReason(metaSpan,metaCaps,renderer,shared,layers,zoom,draftTree!==null||dataDirty||styleDirty):'';
 const recoverSources=workspace==='map'&&sharedEnabled&&(metaSpan===1||!!partialBinding)&&health?.style_features?.partial_composite===true;
 const diagnosticKey=useMemo(()=>JSON.stringify([prefix,recoverSources,renderer,shared,refreshEpoch,partialBinding]),[prefix,recoverSources,renderer,shared,refreshEpoch,partialBinding]);
 // A -> B -> A is still three source lifetimes, even with equal settings.
 const diagnosticIdentity=useMemo(newDiagnosticGeneration,[diagnosticKey]);
 const [diagnosticState,setDiagnosticState]=useState<DiagnosticGeneration>(()=>({identity:diagnosticIdentity,reports:new globalThis.Map()})),[diagnosticFreshEpoch,setDiagnosticFreshEpoch]=useState<number|null>(null);
 const currentDiagnostic=useRef(diagnosticIdentity),pendingDiagnostic=useRef<{identity:string;updates:globalThis.Map<string,DiagnosticUpdate>}|null>(null),diagnosticFrame=useRef(0);
 useLayoutEffect(()=>{currentDiagnostic.current=diagnosticIdentity;},[diagnosticIdentity]);
 useEffect(()=>()=>{cancelAnimationFrame(diagnosticFrame.current);diagnosticFrame.current=0;pendingDiagnostic.current=null;},[]);
 const renderDiagnosticSummary=summarizeDiagnostics(diagnosticsFor(diagnosticState,diagnosticIdentity),shared?.layers??[],Date.now(),zoom);
 const layerDiagnostics=new globalThis.Map(renderDiagnosticSummary.layers);
 if(partialBinding)for(const issue of partialPreview?.issues??[]){if(!layerDiagnostics.has(issue.id))layerDiagnostics.set(issue.id,[{layer_id:issue.id,source_alias:null,code:'tegola_style',mask_source_id:null,reason:issue.reason}]);}
 const noteTileDiagnostic=useCallback((key:string,report:DiagnosticReport|null|undefined,tileZoom:number,generation:string)=>{
  if(!recoverSources||generation!==currentDiagnostic.current)return;
  if(pendingDiagnostic.current?.identity!==generation)pendingDiagnostic.current={identity:generation,updates:new globalThis.Map()};
  const updates=pendingDiagnostic.current.updates;updates.delete(key);updates.set(key,{key,receipt:report,observed:Date.now(),zoom:tileZoom});
  // Publish outside the OpenLayers notification stack, with at most one
  // parent React update per frame. Equal generations share the same source.
  if(!diagnosticFrame.current)diagnosticFrame.current=requestAnimationFrame(()=>{
   diagnosticFrame.current=0;const batch:DiagnosticBatch|null=pendingDiagnostic.current;pendingDiagnostic.current=null;
   if(batch&&batch.identity===currentDiagnostic.current)setDiagnosticState(previous=>mergeDiagnosticBatch(previous,currentDiagnostic.current,batch));
  });
 },[recoverSources]);
 function retryRenderDiagnostics(){const next=refreshEpoch+1;setDiagnosticFreshEpoch(partialBinding||health?.tegola_cache?.selected===true?null:next);setRefreshEpoch(next);}
 const mapRef=useRef<MapApi>(null),initialHome=useRef(false),layerRequest=useRef<AbortController|null>(null),healthRequest=useRef<AbortController|null>(null);
 useEffect(()=>{document.documentElement.dataset.theme=theme;try{localStorage.setItem('map-tile-gpu.theme',theme);}catch{}},[theme]);
 const refreshHealth=useCallback(async()=>{healthRequest.current?.abort();const ctrl=new AbortController();healthRequest.current=ctrl;try{const info=await getJson<Health>(prefix+'/healthz',ctrl.signal);if(ctrl.signal.aborted||healthRequest.current!==ctrl)return;if(!info||typeof info.status!=='string')throw Error("Неизвестный ответ");setHealth(info);setHealthError(info.status==='ok'?'':'Сервер не готов');if(info.gpu_available===false)setRenderer(r=>r==='gpu'?'auto':r);if(!initialHome.current&&isHome(info.view)){initialHome.current=true;setHome(info.view);setZoom(info.view.zoom);}}catch(e){if(!ctrl.signal.aborted)setHealthError("Сервер недоступен");}},[prefix]);
 const refreshLayers=useCallback(async(discardEdits=false)=>{layerRequest.current?.abort();const ctrl=new AbortController();layerRequest.current=ctrl;setLoading(true);setLoadError('');let timeout=false;const timer=window.setTimeout(()=>{timeout=true;ctrl.abort();},60000);try{
   const data=await getJson<unknown>(prefix+'/layers',ctrl.signal);if(!Array.isArray(data))throw Error("Некорректный список");
   if(ctrl.signal.aborted||layerRequest.current!==ctrl)return;
   // Reconcile selection against this accepted server response, not a
   // previously rendered layer array. A structure save may already select
   // a new layer while an old render/effect is still pending.
   const authoritativeIds=[...new Set(data.flatMap(o=>o&&typeof o.id==='string'&&o.id&&typeof o.title==='string'?[o.id as string]:[]))];
   // The active project and layers are one accepted refresh; a failed refresh
   // never empties the last known map or discards unapplied project edits.
   const active=scope?await getJson<ActiveProject>(prefix,ctrl.signal):null;
   if(ctrl.signal.aborted||layerRequest.current!==ctrl)return;
   if(scope&&(!active?.applied||active.id!==scope))throw Error("Некорректный проект");
   if(discardEdits){setDraftTitle(null);setMapDirty(false);setStyleDirty(false);setGeometryInfo(null);setDraftTree(null);setDraftResources(null);setSharedEdit(null);}
   setLayers(previous=>normalizeLayers(data,discardEdits?[]:previous));
   setSelected(current=>current&&authoritativeIds.includes(current)?current:authoritativeIds.at(-1)??null);
   setRefreshEpoch(x=>x+1);
   if(scope&&active){setProject(active.active);setRevision(active.revision??null);setCatalog(null);}
   else optionalJson<Catalog>('/api/catalog',ctrl.signal).then(result=>{if(!ctrl.signal.aborted)setCatalog(result&&Array.isArray(result.sources)&&Array.isArray(result.trees)?result:null);}).catch(()=>{if(!ctrl.signal.aborted)setCatalog(null);});
   return true;
 }catch(e){if(layerRequest.current===ctrl&&(!ctrl.signal.aborted||timeout))setLoadError("Не удалось обновить каталог. Последние известные слои сохранены.");return false;}finally{window.clearTimeout(timer);if(layerRequest.current===ctrl&&(!ctrl.signal.aborted||timeout))setLoading(false);}},[prefix,scope]);
 useEffect(()=>{void refreshHealth();void refreshLayers();const refreshVisible=()=>{if(document.visibilityState==='visible')void refreshHealth();};const timer=setInterval(refreshVisible,20000);document.addEventListener('visibilitychange',refreshVisible);return()=>{clearInterval(timer);document.removeEventListener('visibilitychange',refreshVisible);layerRequest.current?.abort();healthRequest.current?.abort();};},[refreshHealth,refreshLayers]);
 useEffect(()=>{setSettingsInputs(null);setConfiguredSearch('');setConfiguredPage(0);},[scope]);
 useEffect(()=>{if(workspace!=='settings'||!scope)return;const ctrl=new AbortController();setSettingsInputsError(false);
 getJson<ActiveInputs>(prefix+'/available-sources',ctrl.signal).then(result=>{if(!ctrl.signal.aborted&&Array.isArray(result.configured)&&Array.isArray(result.catalog?.sources))setSettingsInputs(result);else if(!ctrl.signal.aborted)setSettingsInputsError(true);}).catch(()=>{if(!ctrl.signal.aborted)setSettingsInputsError(true);});return()=>ctrl.abort();},[workspace,scope,prefix,settingsRetry]);
 const editorLayers=useMemo(()=>declaredDrawingLayers(project,layers),[project,layers]);
 const current=editorLayers.find(l=>l.id===selected),diag=layers.find(l=>l.id===diagnosticLayer);
 const effectiveProject=useMemo(()=>project?{...project,...(draftTitle!==null?{title:draftTitle}:{}),...(draftTree?{nodes:draftTree}:{}),...(draftResources??{})}:null,[project,draftTitle,draftTree,draftResources]);
 const linked=current&&effectiveProject?sharedStyle(effectiveProject,current.id):undefined;
 const stylesEnabled=!!project&&health?.style_features?.linked_styles===true,palettesEnabled=!!project&&health?.style_features?.project_palettes===true;
 const editingShared=!!linked&&sharedEdit===current?.id;
 const [geometryInfo,setGeometryInfo]=useState<{path:string;type:string|null}|null>(null);
 const knownGeometry=!!current?.geometry_type&&!/geometry|collection|mixed|unknown/i.test(current.geometry_type);
 const match=current?.kind==='postgis'&&!knownGeometry?(scope?projectMetadataRef(effectiveProject,current):current.source_id&&current.table_id?{source_id:current.source_id,table_id:current.table_id}:null):null;
 const geometryPath=match?(scope?prefix+'/catalog/':'/api/catalog/')+encodeURIComponent(match.source_id)+'/'+encodeURIComponent(match.table_id):'';
 const resolvingGeometry=(workspace==='map'||workspace==='settings')&&!!geometryPath&&geometryInfo?.path!==geometryPath;
 const styledLayer=current&&geometryInfo?.path===geometryPath&&geometryInfo.type?{...current,geometry_type:geometryInfo.type}:current;
 useEffect(()=>{if(!['map','settings'].includes(workspace)||!geometryPath||geometryInfo?.path===geometryPath)return;const ctrl=new AbortController();
  getJson<{geometry_type?:string}>(geometryPath,ctrl.signal).then(result=>{if(ctrl.signal.aborted)return;const type=typeof result.geometry_type==='string'&&result.geometry_type.trim()?result.geometry_type:null;setGeometryInfo({path:geometryPath,type});if(type&&match)setLayers(ls=>ls.map(l=>l.kind==='postgis'&&l.source_id===match.source_id&&l.table_id===match.table_id?{...l,geometry_type:type}:l));}).catch(()=>{if(!ctrl.signal.aborted)setGeometryInfo({path:geometryPath,type:null})});return()=>ctrl.abort();
 },[geometryPath,workspace,geometryInfo?.path]);

 const inspection=useObjectInspector(prefix,layers,zoom,mapMode==='single'&&!aggregateActive&&!obliqueActive,mapDirty||dataDirty||styleDirty||saving||workspace!=="map",refreshEpoch);
 const unsaved=!!project&&mapDirty||dataDirty||styleDirty;
 // Browser Back/Forward must use the same discard policy as the workspace
 // buttons, before the parent changes project and unmounts the editor.
 useLayoutEffect(()=>{acceptedLocation.current=location.href;},[scope,workspace,guide]);
 useLayoutEffect(()=>{const onPop=(event:PopStateEvent)=>{
  const next=readWorkspace(),nextScope=new URL(location.href).searchParams.get('project')??'',changingProject=nextScope!==scope,changingWorkspace=next!==workspace;
  const message=changingProject&&unsaved?t("Переключить проект без сохранения изменений?"):changingWorkspace&&workspace==='data'&&dataDirty?t("Покинуть данные без сохранения изменений привязок?"):changingWorkspace&&(workspace==='map'||workspace==='settings')&&styleDirty?t("Выйти из редактора без применения текущего стиля?"):'';
  if((changingProject||changingWorkspace)&&saving||message&&!window.confirm(message)){event.stopImmediatePropagation();history.pushState(null,'',acceptedLocation.current);return;}
  acceptedLocation.current=location.href;setGuide(readGuideGoal(location.search));
  if(changingWorkspace){const view=mapRef.current?.currentView();if(health&&isHome(view))setHome(view);setWorkspace(next);setDrawer(null);setSharedEdit(null);setMapExport(false);setSourcePick(null);setDataDirty(false);setStyleDirty(false);}
 };window.addEventListener('popstate',onPop,true);return()=>window.removeEventListener('popstate',onPop,true);},[scope,workspace,unsaved,saving,dataDirty,styleDirty,language,health]);

 const hasPostgis=layers.some(l=>l.kind==='postgis');
 const tegola=health?.tegola_cache;
 const directSql=project?.direct_sql===true;
 const useTegola=!directSql&&(hasPostgis||tegola?.selected===true);
 const tegolaCurrent=!!tegola?.available&&!!revision&&tegola.style_revision===revision;
 // A PUT may already have rebound the old physical cache. Do not start a
 // new compiler/SQL probe using a health reply from the previous style.
 const healthRevisionReady=!!revision&&(health?.project_revision===revision||health?.project_revision===undefined&&tegolaCurrent);
 useEffect(()=>{if(scope&&revision)void refreshHealth();},[scope,revision,refreshHealth]);
 const tegolaTitles=useMemo(()=>Object.fromEntries(layers.map(l=>[l.id,l.title])),[layers]);
 const preparation=useTegolaPreparation({prefix,revision,health:healthError?null:health,dirty:unsaved,busy:saving||loading,onChanged:()=>{
  setPartialPreview(null);void refreshHealth();setRefreshEpoch(e=>e+1);
 },onPartial:(binding,issues)=>{
  if(!revision)return;
  setPartialPreview({revision,binding,issues});setOutputMode('png');setMapMode('single');setMetaSpan(1);setSelecting(false);setDrawing(false);setMapExport(false);setRefreshEpoch(e=>e+1);
 }});
 const autoPrepared=useRef<string|null>(null);
 useEffect(()=>{
  if(!scope||!revision||!health||!healthRevisionReady||healthError||loading||!project||!useTegola||tegolaCurrent||partialBinding||!preparation.canPrepare)return;
  const key=JSON.stringify([scope,revision,preparation.cap]);
  if(autoPrepared.current===key)return;
  autoPrepared.current=key;void preparation.prepare();
 },[scope,revision,health,healthRevisionReady,healthError,loading,project,useTegola,tegolaCurrent,partialBinding,preparation.canPrepare,preparation.cap]);
 const needsTegola=useTegola&&!!scope&&!!revision&&!tegolaCurrent&&!partialBinding;
 // A cache is mandatory for managed/saved SQL and an already selected
 // generation, not for unbound external PostGIS PNG. The backend owns
 // this policy; older servers without the field still enforce it themselves.
 const needsTegolaForPng=needsTegola&&(tegola?.required===true||tegola?.selected===true);

 const [tegolaStyle,setTegolaStyle]=useState<{key:string;style:StyleSpecification|null;error:string}|null>(null);
 const tegolaApprox=tegola?.maplibre_unsupported===true&&tegola?.maplibre_preview_available===true;
 const tegolaKey=scope&&revision&&tegola?.available&&tegola.style_revision===revision&&tegola.map&&health?.style_features?.vector_mvt===true&&!healthError&&!unsaved&&(tegola.maplibre_unsupported===false||tegolaApprox)?prefix+'/tegola/style.json?map='+encodeURIComponent(tegola.map)+'&rev='+encodeURIComponent(revision)+(tegolaApprox?'&preview=true':''):'';
 useEffect(()=>{if(!aggregateActive||!tegolaKey)return;const ctrl=new AbortController();setTegolaStyle(null);getJson<StyleSpecification>(tegolaKey,ctrl.signal).then(style=>{if(!ctrl.signal.aborted&&style.version===8&&style.sources?.['map-data'])setTegolaStyle({key:tegolaKey,style,error:''});else if(!ctrl.signal.aborted)setTegolaStyle({key:tegolaKey,style:null,error:'Invalid Tegola style'});}).catch(e=>{if(!ctrl.signal.aborted)setTegolaStyle({key:tegolaKey,style:null,error:String(e)});});return()=>ctrl.abort();},[aggregateActive,tegolaKey,refreshEpoch]);
 const tegolaLoading=useTegola&&!!tegolaKey&&tegolaStyle?.key!==tegolaKey;
 const aggregatePlan=useTegola?{style:tegolaKey&&tegolaStyle?.key===tegolaKey?tegolaStyle.style:null,reason:!scope?t('Для PBF из PostGIS выберите или создайте сохранённый проект.'):unsaved?t('Сначала сохраните изменения проекта.'):health?.style_features?.vector_mvt!==true?t('Выдача PBF отключена оператором: MAP_MVT_ENABLE=1.'):!tegola?.available?t('Подготовьте и активируйте Tegola в настройках проекта.'):tegola.style_revision!==revision?t('Поколение Tegola не соответствует сохранённому стилю.'):tegola.maplibre_unsupported!==false&&!tegolaApprox?t('Сохранённый стиль не полностью совместим с PBF'):tegolaStyle?.error??''}:legacyAggregatePlan;

 function captureMapVision(){const v=mapRef.current?.currentView();return project&&revision&&workspace==='map'&&!aggregateActive&&!obliqueActive&&!partialBinding&&!saving&&!loading&&!unsaved&&mapMode==='single'&&metaSpan===1&&shared&&!shared.preview?.some(l=>l.style!==undefined||l.opacity!==undefined||l.blend_mode!==undefined)&&isHome(v)?{expected_revision:revision,...v,layers:shared.layers,priorities:shared.priorities,buffer:shared.buffer,renderer}:null;}
 const drawingLeaf=project&&selected?projectLeaf(project.nodes,selected):undefined;
 const drawingSource=project?.sources.find((s):s is DrawingSource=>s.kind==='drawing'&&(s.host_layer_id?s.host_layer_id===selected:s.id===drawingLeaf?.source_id));
 const baseDrawingSource=project?.sources.find(s=>s.id===drawingLeaf?.source_id);
 const eligibleGeometry=(()=>{const type=(styledLayer?.geometry_type??'').toLowerCase();return /^(multi)?point$/.test(type)?'point':/^(multi)?linestring$/.test(type)?'line':/^(multi)?polygon$/.test(type)?'polygon':undefined;})();
 const canEnableDrawing=!!current?.localAdditionsEligible&&!drawingSource&&!!eligibleGeometry&&(baseDrawingSource?.kind==='configured'||baseDrawingSource?.kind==='catalog');
 const drawingLayerIds=new Set(flatNodes(project?.nodes??[]).filter(({node})=>node.kind==='layer'&&project?.sources.some(s=>s.kind==='drawing'&&(s.host_layer_id?s.host_layer_id===node.id:s.id===node.source_id))).map(({node})=>node.id));
 const canDraw=!!project&&!!revision&&!partialBinding&&!unsaved&&!saving;
 useEffect(()=>{if(!canDraw)setDrawing(false);},[canDraw]);
 useEffect(()=>{setDrawing(false);setDrawTool('free');setPendingDraw(null);setDrawName('');setDrawNote('');},[selected,workspace]);
 async function createDrawing(title:string,geometry:DrawingGeometry){
  if(!canDraw||!revision)return;setSaving(true);setProjectNotice('');setDrawStatus('');
  try{
   const id='draw-'+Array.from(crypto.getRandomValues(new Uint8Array(8)),v=>v.toString(16).padStart(2,'0')).join('');
   const result=await postJson<ActiveProject>(prefix+'/drawings',{id,title,geometry,expected_revision:revision});
   if(!result.applied||result.id!==scope)throw Error('Project activation not confirmed');
   setProject(result.active);setRevision(result.revision??null);setSelected(id);setRefreshEpoch(x=>x+1);setDataRevision(x=>x+1);setLoading(true);void refreshLayers();docks.ensure('right');setDrawStatus('Слой создан.');
  }catch(e){setProjectNotice(e instanceof Error?e.message:String(e));}finally{setSaving(false);}
 }
 async function enableDrawing(){
  if(!canDraw||!revision||!selected||!canEnableDrawing||!eligibleGeometry)return;
  setSaving(true);setProjectNotice('');setDrawStatus('');
  try{
   const id='draw-'+Array.from(crypto.getRandomValues(new Uint8Array(8)),v=>v.toString(16).padStart(2,'0')).join('');
   const result=await postJson<ActiveProject>(prefix+'/drawings/overlay',{id,layer_id:selected,geometry:eligibleGeometry,expected_revision:revision});
   if(!result.applied||result.id!==scope)throw Error('Project activation not confirmed');
   setProject(result.active);setRevision(result.revision??null);setRefreshEpoch(x=>x+1);setDataRevision(x=>x+1);void refreshLayers();setDrawStatus('Дополнения включены.');setSelecting(false);setDrawTool('free');setDrawing(true);
  }catch(e){setProjectNotice(e instanceof Error?e.message:String(e));}finally{setSaving(false);}
 }
 async function appendDrawing(value:{geometry:unknown;name:string;note:string}){
  if(!canDraw||!revision||!drawingSource)return;
  setDrawing(false);setPendingDraw(value);setSaving(true);setProjectNotice('');setDrawStatus('');
  try{
   const result=await postJson<ActiveProject>(prefix+'/drawings/'+drawingSource.id+'/features',{expected_revision:revision,expected_data_revision:drawingSource.revision,feature:value.geometry,name:value.name,note:value.note});
   if(!result.applied||result.id!==scope)throw Error('Drawing activation not confirmed');
   setProject(result.active);setRevision(result.revision??null);setPendingDraw(null);setRefreshEpoch(x=>x+1);setDataRevision(x=>x+1);void refreshLayers();setDrawStatus('Объект сохранён.');
  }catch(e){setProjectNotice(e instanceof Error?e.message:String(e));}finally{setSaving(false);}
 }

 useEffect(()=>{if(!unsaved)return;const warn=(e:BeforeUnloadEvent)=>{e.preventDefault();e.returnValue='';};window.addEventListener('beforeunload',warn);return()=>window.removeEventListener('beforeunload',warn);},[unsaved]);
 function go(next:Workspace){if(next===workspace)return true;if(saving)return false;if(workspace==='data'&&dataDirty&&!window.confirm(t("Покинуть данные без сохранения изменений привязок?")))return false;if((workspace==='map'||workspace==='settings')&&styleDirty&&!window.confirm(t("Выйти из редактора без применения текущего стиля?")))return false;const view=live3d?liveView:mapRef.current?.currentView();if(health&&isHome(view))setHome(view);const url=new URL(location.href);if(next==='map')url.searchParams.delete('workspace');else url.searchParams.set('workspace',next==='export'?'atlas':next);history.pushState(null,'',url);setWorkspace(next);setDrawer(null);setSharedEdit(null);setDataDirty(false);setStyleDirty(false);setMapExport(false);setSourcePick(null);return true;}
 function selectProject(id:string){if(saving)return;if(unsaved&&!window.confirm(t("Переключить проект без сохранения изменений?")))return;onScope(id);}
 function editNode(id:string,focus:'filter'|'properties'='properties'){if(!project||saving)return;if(styleDirty&&!window.confirm(t("Открыть свойства без применения текущего стиля?")))return;setStructure({kind:'edit',id,focus});}
 function addNode(kind:'group'|'layer',parent:string|null){if(!project||saving)return;if(styleDirty&&!window.confirm(t("Открыть редактор без применения текущего стиля?")))return;setStructure({kind,parent});}
 function dropNode(sourceId:string,targetId:string,position:NodeDrop){if(!effectiveProject||saving||styleDirty)return;const tree=mergeProjectLayers(effectiveProject,layers).nodes,next=moveNodeRelative(tree,sourceId,targetId,position);if(next===tree||flatNodes(next).some(f=>f.depth>=8))return;const groupError=queryGroupTreeError(next);if(groupError){setProjectNotice(groupError);return;}setDraftTree(next);const rank=new globalThis.Map(projectOrder(next).map((id,i)=>[id,i]));setLayers(ls=>[...ls].sort((a,b)=>(rank.get(a.id)??1e9)-(rank.get(b.id)??1e9)));setMapDirty(true);setProjectNotice("Порядок слоёв изменён. Сохраните проект, чтобы применить условия групп.");}
 async function nodeAction(id:string,action:'copy'|'delete'){if(!effectiveProject||saving||styleDirty)return;const draft=mergeProjectLayers(effectiveProject,layers),node=flatNodes(draft.nodes).find(f=>f.node.id===id)?.node;if(!node)return;let next:ProjectNode[];if(action==='delete'){const count=node.kind==='group'?flatNodes(node.children).filter(f=>f.node.kind==='layer').length:1;if(!window.confirm(t("Удалить {kind} «{title}»{count}? Источники и файлы останутся.",{kind:t(node.kind==="group"?"группу":"слой"),title:node.title,count:node.kind==="group"&&count?t(" (слоёв: {count})",{count}):""})))return;next=removeNode(draft.nodes,id);}else{const copy=duplicateNode(draft.nodes,id);if(!copy)return;next=copy.nodes;}setSaving(true);try{await applyStructure({...draft,nodes:next});}catch(e){setProjectNotice("Не удалось изменить дерево: "+(e instanceof Error?e.message:t("ошибка")));}finally{setSaving(false);}}
 async function persistProject(){
  if(!project||!scope||saving||dataDirty||styleDirty)return;
  if(!effectiveProject?.title.trim()){setProjectNotice(t('Укажите название проекта.'));return;}
  setSaving(true);setProjectNotice('');
  try{
   const view=mapRef.current?.currentView()??home;
   const next=mergeProjectLayers({...effectiveProject!,...(isHome(view)?{view}: {})},layers);
   const active=await putJson<ActiveProject>(prefix,next,revision);
   if(!active.applied)throw Error("Сервер не подтвердил активацию");
   setProject(active.active);setDraftTitle(null);setRevision(active.revision??null);setDraftTree(null);setDraftResources(null);setMapDirty(false);if(isHome(active.active.view))setHome(active.active.view);const positions=new globalThis.Map<string,number>(projectOrder(active.active.nodes).map((id,i)=>[id,i]));const savedLayers=new globalThis.Map(layers.map(l=>[l.id,l]));setLayers(ls=>ls.map(l=>{const saved=savedLayers.get(l.id);return saved?{...l,style:saved.override??saved.style,override:l.override===saved.override?null:l.override,serverOpacity:saved.opacity,serverBlendMode:saved.blend_mode??"normal",mvtEligible:false}:l;}).sort((a,b)=>(positions.get(a.id)??1e9)-(positions.get(b.id)??1e9)));setRefreshEpoch(x=>x+1);setProjectNotice("Настройки сохранены в проекте. WMS и XYZ используют новый стиль.");void refreshLayers();
  }catch(e){setProjectNotice("Не удалось сохранить: "+(e instanceof Error?e.message:t("неизвестная ошибка")));}finally{setSaving(false);}
 }
 async function applyStructure(next:ProjectDraft,viewOverride?:HomeView){
  setSaving(true);setProjectNotice('');try{const view=viewOverride??mapRef.current?.currentView()??home;
  const active=await putJson<ActiveProject>(prefix,{...next,...(isHome(view)?{view}:{})},revision);
  if(!active.applied||active.id!==scope)throw Error("Сервер не подтвердил активацию проекта");
  const previousIds=new Set(project?projectOrder(project.nodes):[]),nextIds=projectOrder(active.active.nodes),added=nextIds.filter(id=>!previousIds.has(id));
  setProject(active.active);setDraftTitle(null);setRevision(active.revision??null);setGeometryInfo(null);setDraftTree(null);setDraftResources(null);setSharedEdit(null);setMapDirty(false);setDataDirty(false);setStyleDirty(false);setLoading(true);setLayers([]);setSelected(id=>added.at(-1)??(id&&nextIds.includes(id)?id:nextIds.at(-1)??null));setRefreshEpoch(x=>x+1);
  if(isHome(active.active.view))setHome(active.active.view);
  // Acknowledge and close only when both the new project and its layer
  // catalog have arrived. The editor stays busy during refresh; a slow
  // network must not expose an empty or stale inspector as a saved state.
  const refreshed=await refreshLayers();
  setStructure(null);setDataRevision(v=>v+1);
  if(refreshed)setProjectNotice("Изменения сохранены.");
  else{setProjectNotice("Изменения сохранены. Не удалось обновить каталог слоёв.");setLoadError("Не удалось обновить каталог слоёв.");}
  }finally{setSaving(false);}
 }
 async function applyRegionalImagery(asset:AssetRef,date:string){
  if(!project||!scope||saving||unsaved||health?.public_viewer===true)throw Error('Сначала сохраните изменения проекта.');
  const active=await getJson<ActiveProject>(prefix);
  if(!active.applied||active.id!==scope||(active.revision&&active.revision!==revision)||JSON.stringify(active.active)!==JSON.stringify(project))throw Error('Проект изменился на сервере. Обновите карту и повторите предложение.');
  const {draft,layerId}=attachOnlineImagery(project,asset,date);
  if(draft!==project)await applyStructure(draft);
  setObliqueCamera(camera=>({...camera,imagery:layerId,imageryOpacity:100,imageryRoofs:false,imageryBlend:'normal'}));
 }
 async function applyProjectTerrain(next:ProjectDraft,view?:HomeView){
  if(!project||!scope||saving||unsaved)throw Error('Сначала сохраните изменения проекта.');
  const active=await getJson<ActiveProject>(prefix);if(!active.applied||(active.revision&&active.revision!==revision)||JSON.stringify(active.active)!==JSON.stringify(project))throw Error('Проект изменился на сервере. Обновите карту и повторите предложение.');
  await applyStructure(next,view);setMapTool(null);if(workspace==='data'){const url=new URL(location.href);url.searchParams.delete('workspace');history.pushState(null,'',url);setWorkspace('map');setDrawer(null);}
 }
 async function applyAiProject(rows:ProjectProposal[],expected:string,save:boolean){
  if(effectiveProject&&rows.some(r=>r.style&&sharedStyle(effectiveProject,r.layer_id)))throw Error(t("ИИ не изменяет связанный стиль автоматически. Отвяжите слой или явно редактируйте общий стиль."));
  const next=applyProjectProposals(layers,rows,expected);
  if(!save){setLayers(next);setMapDirty(true);return;}
  if(!project||!scope||saving)throw Error("Выберите активный проект для сохранения");
  setSaving(true);
  try{
   const current=await getJson<ActiveProject>(prefix);
   if(!current.applied||(current.revision&&current.revision!==revision)||JSON.stringify(current.active)!==JSON.stringify(project))throw Error("Проект изменился на сервере. Обновите карту и повторите предложение.");
   const view=mapRef.current?.currentView()??home;
   const draft=mergeProjectLayers({...effectiveProject!,...(isHome(view)?{view}:{})},next);
   const active=await putJson<ActiveProject>(prefix,draft,revision);
   if(!active.applied||active.id!==scope)throw Error("Сервер не подтвердил сохранение");
   setProject(active.active);setDraftTitle(null);setRevision(active.revision??null);setDraftTree(null);setDraftResources(null);setMapDirty(false);setLayers(next.map(l=>({...l,style:l.override??l.style,override:null,serverOpacity:l.opacity,serverBlendMode:l.blend_mode??"normal",mvtEligible:false})));setRefreshEpoch(x=>x+1);setProjectNotice("Стиль всего проекта сохранён. WMS и XYZ используют новые стили.");void refreshLayers();
  }finally{setSaving(false)}
 }
 function patch(id:string,change:Partial<Layer>){
  if(effectiveProject&&(change.override!==undefined||change.style!==undefined)&&sharedStyle(effectiveProject,id)){setProjectNotice("ИИ не изменяет связанный стиль автоматически. Отвяжите слой или явно редактируйте общий стиль.");return false;}
  if(Object.keys(change).some(k=>k!=='geometry_type'))setMapDirty(true);setLayers(ls=>ls.map(l=>l.id===id?{...l,...change}:l));return true;
 }
 function applyStyleResources(next:ProjectDraft){
  if(!effectiveProject||saving)throw Error(t("Сначала сохраните изменения проекта."));
  setDraftTree(next.nodes);setDraftResources({style_library:next.style_library,palettes:next.palettes});
  const byId=new globalThis.Map(flatNodes(next.nodes).filter(f=>f.node.kind==='layer').map(f=>[f.node.id,f.node as Extract<ProjectNode,{kind:'layer'}>]));
  setLayers(ls=>ls.map(l=>{const n=byId.get(l.id);return n&&JSON.stringify(n.style)!==JSON.stringify(l.override??l.style)?{...l,override:structuredClone(n.style)}:l;}));
  setMapDirty(true);setDataRevision(v=>v+1);
 }
 function applyLinkedPaint(s:Style|null){
  if(!s||!linked||!effectiveProject||!editingShared)return;
  try{applyStyleResources(updateSharedStyle(mergeProjectLayers(effectiveProject,layers),linked.id,s));}
  catch(e){setProjectNotice(e instanceof Error?e.message:"Проверьте значения стиля");}
 }
 function disconnectCurrent(){
  if(!current||!effectiveProject||styleDirty)return;
  applyStyleResources(disconnectLayerStyle(mergeProjectLayers(effectiveProject,layers),current.id));setSharedEdit(null);
 }
 async function reloadRestored(kind?:"style"){
  setSaving(true);setHistoryOpen(false);setDraftTitle(null);setDraftTree(null);setDraftResources(null);setSharedEdit(null);setStyleLibraryOpen(false);setMapDirty(false);setDataDirty(false);setStyleDirty(false);
  setLayers([]);setSelected(null);setGeometryInfo(null);setDataRevision(v=>v+1);setRefreshEpoch(v=>v+1);
  try{
    const active=await getJson<ActiveProject>(prefix);
    if(active.applied&&active.id===scope){setProject(active.active);setRevision(active.revision??null);if(isHome(active.active.view))setHome(active.active.view);}
    await refreshLayers();
    setProjectNotice(kind==="style"?"Встроенный стиль обновлён. Данные не изменены.":"Версия восстановлена. Настройки и карта обновлены.");
  }catch{setProjectNotice(kind==="style"?"Стиль обновлён на сервере. Обновите карту.":"Версия восстановлена на сервере. Обновите карту.");}finally{setSaving(false);}
 }
 function order(id:string,delta:number){setMapDirty(true);setLayers(ls=>{if(scope)return effectiveProject?moveProjectLayer(effectiveProject,ls,id,delta):ls;const i=ls.findIndex(l=>l.id===id),j=i+delta;if(i<0||j<0||j>=ls.length)return ls;const next=[...ls];[next[i],next[j]]=[next[j],next[i]];return next;});}
 function all(ids:string[],visible:boolean){setMapDirty(true);const set=new Set(ids);setLayers(ls=>ls.map(l=>set.has(l.id)?{...l,visible}:l));}
 function selectLayer(id:string){if(id===selected){if(workspace==='map'){docks.ensure('right');setDrawer('inspector');setMapExport(false);}return true;}if(id!==selected&&styleDirty&&!window.confirm(t("Перейти к другому слою без применения текущего стиля?")))return false;if(id!==selected)setSharedEdit(null);setSelected(id);setStyleDirty(false);if(workspace==='map'){docks.ensure('right');setDrawer('inspector');setMapExport(false);}return true;}
 function switchOutput(next:'png'|'pbf'|'3d'){if(next!=='png'&&partialBinding){setProjectNotice(t('Частичный просмотр нельзя публиковать или экспортировать.'));return;}if(next===outputMode&&mapMode==='single')return;setLive3d(false);const view=live3d?liveView:mapRef.current?.currentView();if(isHome(view))setHome(view);setOutputMode(next);setMapMode('single');setSelecting(false);setDrawing(false);if(next!=='png')setMapExport(false);}
 const rawPbfIssues=(aggregatePlan.style?.metadata as Record<string,unknown>|undefined)?.['rustmap:limitations'];
 const pbfIssues=Array.isArray(rawPbfIssues)?rawPbfIssues.filter((i):i is {id:string;title:string;reason:string}=>!!i&&typeof i==='object'&&typeof i.id==='string'&&typeof i.title==='string'&&typeof i.reason==='string'):[];
 const pbfReason:Record<string,string>={source_not_portable:'Источник не поддерживается',feature_filter_not_portable:'Фильтр объектов не поддерживается',feature_zoom_field_unavailable:'Недоступно поле масштабов',categorical_fill_field_unavailable:'Недоступно поле заливки',label_field_or_format_unavailable:'Недоступно поле или формат подписи',label_layout_approximated:'Упрощённое размещение подписей',fill_pattern_not_portable:'Штриховка и узор пропущены',spatial_mask_not_portable:'Маска пропущена',paint_expressions_not_portable:'Сложные выражения пропущены',road_effects_not_portable:'Дополнительные дорожные эффекты пропущены',custom_symbols_not_portable:'Пользовательские знаки пропущены',native_generalization_approximated:'Упрощённая генерализация',line_dash_phase_approximated:'Упрощённая фаза штрихов',blend_mode_not_portable:'Режим смешивания пропущен',no_portable_paint:'Нет поддерживаемого оформления',native_geometry_quantized:'Геометрия закодирована в MVT'};
 function downloadAggregate(){if(!aggregatePlan.style)return;const url=URL.createObjectURL(new Blob([JSON.stringify(aggregatePlan.style,null,2)],{type:'application/json'}));const link=document.createElement('a');link.href=url;link.download='rustmap-composite-pbf-style.json';link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}
 function openTechnical(){if(styleDirty&&!window.confirm(t('Выйти из редактора без применения текущего стиля?')))return;if(go('map')){if(aggregateActive||obliqueActive)switchOutput('png');setStyleDirty(false);setMapExport(true);docks.ensure('right');setDrawer('inspector');}}
 function chooseConnection(pick:SourcePick){if(!project||!go('data'))return;setSourcePick(pick);}
 function openDataLayer(id:string){if(go('map'))selectLayer(id);}
 function openLiveCache(_sourceId:string){if(go('settings'))requestAnimationFrame(()=>document.querySelector(directSql?'#source-render-mode':'#live-vector-cache')?.scrollIntoView({block:'start'}));}
 function openExport(){if(partialBinding){setProjectNotice(t('Частичный просмотр нельзя публиковать или экспортировать.'));return;}if(go('export'))setDrawer('inspector');}
 function closeGuide(restoreFocus=true){const url=new URL(location.href);if(url.searchParams.has('guide')){url.searchParams.delete('guide');history.replaceState(history.state,'',url);}setGuide(null);if(restoreFocus)requestAnimationFrame(()=>guideButton.current?.focus());}
 function openGuideTarget(target:GuideTarget){
  closeGuide(false);
  if(target==='ai'){if(!go('map'))return;setDrawer(null);setAssistantOpen(true);return;}
  if(target==='projects'||target==='data'||target==='modes'){if(go(target==='data'?'data':'settings'))requestAnimationFrame(()=>{if(target==='modes'){const d=document.querySelector<HTMLDetailsElement>('.data-advanced');if(d)d.open=true;}document.querySelector<HTMLElement>(target==='modes'?'.data-advanced .shared-overlap select':target==='data'?'.data-add-section select':'.project-picker select')?.focus();});return;}
  if(target==='export'){openExport();return;}
  if(!go('map'))return;
  if(target==='layers'){docks.ensure('left');setDrawer('layers');requestAnimationFrame(()=>leftDock.current?.querySelector<HTMLElement>('.search input')?.focus());return;}
  if(target==='terrain'||target==='legend'){setMapTool(target);return;}docks.ensure('right');setDrawer('inspector');requestAnimationFrame(()=>rightDock.current?.focus());
 }
 function selectRegion(){setSelecting(v=>!v);if(!selecting)setDrawer(null);}
 function saveTemplate(template:Template){const next=[...templates.filter(t=>t.name!==template.name),template];if(next.length>200||!saveTemplates(next,scope))return false;setTemplates(next);return true;}
 function importTemplates(items:Template[]){const next=[...templates,...items];if(next.length>200||new Set(next.map(t=>t.name)).size!==next.length||!saveTemplates(next,scope))return false;setTemplates(next);return true;}
 function deleteTemplate(name:string){const next=templates.filter(t=>t.name!==name);if(!saveTemplates(next,scope))return false;setTemplates(next);return true;}
 const healthOk=health?.status==='ok'&&!healthError,renderLabel=health?.backend==='cuda'?'CUDA':health?.backend==='gpu'?'wgpu':health?.backend==='cpu'?'CPU':health?.backend??t("неизвестно");
 const configuredStorageKinds=Array.from(new Set(settingsInputs?.configured.map(l=>l.kind)??[])).sort();
 const configuredMatches=settingsInputs?.configured.filter(l=>(configuredStorage==='all'||!configuredStorageKinds.includes(configuredStorage)||l.kind===configuredStorage)&&(l.title+' '+l.id+' '+(kindLabel[l.kind]||l.kind)).toLowerCase().includes(configuredSearch.toLowerCase()))??[];
 const configuredPageCount=Math.max(1,Math.ceil(configuredMatches.length/12)),configuredSafePage=Math.min(configuredPage,configuredPageCount-1);
 const layerInspector=current?<><div className="selected-title"><span className="tag">{drawingSource?<><PenLine size={12} aria-hidden="true"/>{t(drawingSource.host_layer_id?"Локальные дополнения":"Редактируемый")}</>:<><Lock size={12} aria-hidden="true"/>{t("Источник: только чтение")} · {t(kindLabel[current.kind]||current.kind)}</>}</span><h2>{current.title}</h2><ZoomRange min={current.min_zoom} max={current.max_zoom} current={zoom}/>{project&&<div className="selected-layer-actions"><StudioButton data-tool-help="layer-properties" className="secondary" onClick={()=>editNode(current.id)}><Settings2 size={15}/> {t("Свойства")}</StudioButton>{!drawingSource&&current.kind==='postgis'&&<StudioButton className="secondary" data-tool-help="filter" title={t("Условия отбора из базы данных")} onClick={()=>editNode(current.id,'filter')}><Filter size={15}/> {t("Фильтр данных")}</StudioButton>}</div>}</div>{health?.style_features?.layer_blend===true&&<CompositionOptions compact value={current.blend_mode} opacity={current.opacity} onChange={p=>patch(current.id,p)}/>}{stylesEnabled&&effectiveProject&&current.style&&!['raster','hillshade'].includes(current.kind)&&<SharedStyleControl draft={effectiveProject} layer={current} editing={editingShared} onManage={()=>{setSharedEdit(null);setStyleLibraryOpen(true)}} onEdit={()=>setSharedEdit(current.id)} onDisconnect={disconnectCurrent} disabled={saving||dataDirty||styleDirty}/>}
    {resolvingGeometry?<p className="small muted" role="status">{t("Определяем тип геометрии…")}</p>:linked&&!editingShared?<p className="small muted">{t("Оформление берётся из общего стиля.")}</p>:<StyleEditor scene3dSupport={obliqueActive} templateRequest={templateRequest?.id===current.id?templateRequest.token:undefined} onTemplateRequestHandled={()=>setTemplateRequest(null)} rasterProperties={!!project&&((current.kind==="raster"&&health?.style_features?.raster_display===true)||current.kind==="hillshade")} key={current.id+(editingShared?':shared':'')} layer={styledLayer!} sharedEditing={editingShared} palettes={palettesEnabled?effectiveProject?.palettes:undefined} expressionSupport={health?.style_features?.style_expressions===true} symbolPassSupport={health?.style_features?.symbol_passes===true} polygonFillSupport={health?.style_features?.polygon_fills===true} zoom={zoom} lineOptionsSupport={health?.style_features?.line_options===true} lineGradeSupport={health?.style_features?.line_grade===true} pointOutlineSupport={health?.style_features?.point_outline===true} featureFillSupport={health?.style_features?.feature_fill===true} spatialMaskSupport={health?.style_features?.spatial_mask===true} layers={layers} onApply={(s:Style|null)=>{if(editingShared)applyLinkedPaint(s);else patch(current.id,{override:s});}} templates={templates} projectTemplates={effectiveProject?.style_library?.map(s=>({name:s.title,style:s.style}))} onSaveTemplate={saveTemplate} onDeleteTemplate={deleteTemplate} onImportTemplates={importTemplates} labelFonts={health?.label_fonts} labelSupport={health?.style_features?.labels===true||!!current.style?.label} curvedLabelSupport={health?.style_features?.curved_labels===true} dashSupport={health?.style_features?.dash===true||!!current.style?.dash} casingSupport={health?.style_features?.casing===true||!!current.style?.casing} symbolSupport={health?.style_features?.symbol===true||!!current.style?.symbol} hatchSupport={health?.style_features?.hatch===true||!!current.style?.hatch} patternSupport={health?.style_features?.pattern===true} pointAssetSupport={health?.style_features?.point_asset===true} civilSymbolSupport={health?.style_features?.civil_symbols===true} patternPrefix={prefix} onDirty={setStyleDirty}/>}</>:<div className="empty-panel" role={loading?"status":undefined}><Palette size={27}/><p>{t(loading?"Загрузка каталога":loadError?"Не удалось обновить каталог слоёв.":"Выберите слой в каталоге, чтобы настроить его стиль.")}</p></div>;
 return <div className={"app-shell workspace-shell-"+workspace}>
  <header className="topbar">
   <a className="brand" href="/" title={t("На главную")}><div className="brand-icon"><Layers3 size={23}/></div><div><strong>RustMap <span>Studio</span></strong><small>{t("КАРТОГРАФИЧЕСКИЙ РЕНДЕРЕР")}</small></div></a>
   <div className="topbar-center studio-project-title"><span title={effectiveProject?.title??t("Карта сервера")}>{effectiveProject?.title??t("Карта сервера")}</span>{project&&<StudioButton className="secondary studio-save" data-tool-help="save" aria-label={t("Сохранить настройки проекта")} disabled={saving||dataDirty||styleDirty} onClick={persistProject}><Save size={16}/><span>{saving?t("Сохранение…"):t("Сохранить")}</span></StudioButton>}{workspace!=="settings"&&project&&revision&&<StudioButton className="secondary studio-save" data-tool-help="history" aria-label={t("История версий")} disabled={saving||unsaved} onClick={()=>setHistoryOpen(true)}><History size={16}/><span>{t("История")}</span></StudioButton>}{unsaved&&<span className="tag pending" role="status">{t("Не сохранено")}</span>}</div>
   <div className="topbar-right">{workspace==="map"&&<><StudioButton className="icon-btn studio-map-tool" data-tool-help="inspect" aria-label={t("Объекты карты")} aria-pressed={inspection.open} disabled={aggregateActive||obliqueActive} title={aggregateActive||obliqueActive?t("Для выделения области, экспорта и рисования используйте PNG."):t("Объекты карты")} onClick={inspection.toggle}><ScanSearch size={17}/></StudioButton><button className="icon-btn studio-map-tool" data-tool-help="terrain" aria-label={t("Рельеф карты")} title={t("Рельеф карты")} onClick={()=>{if(aggregateActive||obliqueActive)switchOutput('png');setMapTool('terrain');}}><Mountain size={17}/></button><StudioButton className="icon-btn studio-map-tool" data-tool-help="legend" aria-label={t("Условные знаки")} title={t("Условные знаки")} onClick={()=>setMapTool('legend')}><Layers3 size={17}/></StudioButton><StudioButton className="icon-btn studio-map-tool" data-tool-help="tiles" aria-label={t("Создать тайлы и PNG")} title={t("Создать тайлы и PNG")} onClick={openTechnical}><Download size={17}/></StudioButton></>}<StudioButton className="icon-btn project-ai-launch" aria-label={t("ИИ · оформление всей карты")} title={t("ИИ · оформление всей карты")} disabled={saving||dataDirty||styleDirty} onClick={()=>setAssistantOpen(true)}><Palette size={17}/><span>{t("ИИ")}</span></StudioButton>
    <div id="health" data-status={healthOk?'ok':healthError?'error':'loading'} className={'health-pill '+(healthOk?'healthy':healthError?'unhealthy':'')} role="status" title={health?.adapter||renderLabel}><Activity size={15}/><span>{healthOk?t("Сервер доступен"):(healthError?t(healthError):t("Подключение"))}</span><b>{healthOk?(health.software?'Software GPU':renderLabel):''}</b></div>
    <button ref={guideButton} className="icon-btn docs-link guide-launch" type="button" aria-label={t("Гид и документация")} title={t("Гид и документация")} aria-haspopup="dialog" aria-expanded={guide!==null} onClick={()=>setGuide('projects')}><BookOpen size={18}/><span>{t("Гид")}</span></button>
    <ToolHelp/><select className="studio-language" aria-label={t("Язык интерфейса")} title={t("Язык интерфейса")} value={language} onChange={e=>setLanguage(e.target.value as "ru"|"en")}><option value="ru" lang="ru">RU</option><option value="en" lang="en">EN</option></select><StudioButton className="icon-btn theme-toggle" data-tool-help="theme" aria-label={t("Сменить тему")} title={t("Сменить тему")} onClick={()=>setTheme(theme==='dark'||theme==='system'&&matchMedia('(prefers-color-scheme: dark)').matches?'light':'dark')}>{theme==='dark'?<Sun size={18}/>:<Moon size={18}/>}</StudioButton>
   </div>
  </header>
  <nav className="workspace-nav" aria-label={t("Разделы студии")}>
   {([['settings','Настройки',Settings2],['data','Данные',Database],['map','Карта',Map],['export','Атлас',BookMarked]] as const).map(([id,label,Icon])=><button type="button" key={id} data-tool-help={id} className={workspace===id&&!(id==='map'&&obliqueActive)?'active':''} aria-current={workspace===id&&!(id==='map'&&obliqueActive)?'page':undefined} title={t(label)} onClick={()=>{if(id==='export')openExport();else if(go(id)&&id==='map'&&outputMode==='3d')switchOutput('png')}}><Icon size={17}/><span className="workspace-tab-label">{t(label)}</span></button>)}
   {health?.oblique3d===true&&<button type="button" className={'oblique-tab '+(obliqueActive?'active':'')} aria-current={obliqueActive?'page':undefined} title={t('3D-тайлы')} disabled={!!partialBinding} onClick={()=>{if(go('map'))switchOutput('3d')}}><Box size={17}/><span className="workspace-tab-label">{t('3D-тайлы')}</span></button>}
   {workspace==='map'&&<div className="desktop-dock-actions"><DockToggle side="left" open={docks.layout.leftOpen} onClick={()=>docks.toggle('left')}/><DockToggle side="right" open={docks.layout.rightOpen} onClick={()=>docks.toggle('right')}/></div>}
   <div className="mobile-project-status"><span>{effectiveProject?.title??t("Карта сервера")}</span>{unsaved&&<span className="tag pending">{t("Не сохранено")}</span>}{project&&<StudioButton className="secondary" data-tool-help="save" aria-label={t("Сохранить проект на мобильном")} disabled={saving||dataDirty||styleDirty} onClick={persistProject}><Save size={15}/></StudioButton>}</div>
  </nav>
  <span className="studio-visually-hidden" role="status">{t(drawStatus)}</span>
  {projectNotice&&<div className="project-notice-bar" role="status">{translateIssue(t,projectNotice)}<StudioButton className="icon-btn" aria-label={t("Закрыть сообщение проекта")} onClick={()=>setProjectNotice('')}><X size={15}/></StudioButton></div>}
  {workspace==='settings'||workspace==='data'?<main className={"data-workspace data-workspace-linear "+(workspace==='settings'?'settings-workspace':'sources-workspace')}>
   <div className="workspace-heading"><h1>{t(workspace==='settings'?"Настройки":"Данные")}</h1><StudioButton className="secondary" onClick={()=>go(workspace==='settings'?'data':'map')}>{workspace==='settings'?<Database size={16}/>:<Map size={16}/>} {t(workspace==='settings'?"К данным":"На карту")}</StudioButton></div>
   <div className="data-workspace-grid">
   {workspace==='settings'?<>
    <StudioCard className="data-card data-project-card data-project-top">
     <ProjectPicker selected={scope} onSelect={selectProject} onSave={persistProject} onEdit={()=>{}} saving={saving} canSave={!!project} notice="" currentTitle={effectiveProject?.title} hideActions/>
     {project&&<label className="field data-project-name">{t("Название проекта")}<input aria-label={t("Название текущего проекта")} title={effectiveProject!.title} value={effectiveProject!.title} maxLength={100} onChange={e=>{setDraftTitle(e.target.value);setMapDirty(true);}}/></label>}
     {project&&revision&&<StudioButton className="secondary" disabled={saving||unsaved} onClick={()=>setHistoryOpen(true)}><History size={16}/> {t("История версий")}</StudioButton>}
    </StudioCard>

    {scope&&settingsInputsError&&<section className="data-card"><p role="alert">{t("Не удалось загрузить доступные подключения.")}</p><StudioButton className="secondary" onClick={()=>setSettingsRetry(n=>n+1)}><RefreshCw size={15}/> {t("Повторить")}</StudioButton></section>}
    {(settingsInputs||catalog)&&<Suspense fallback={<DeferredStatus/>}><ConnectionsPanel sources={(settingsInputs?.catalog??catalog)!.sources} onSelect={project?(choice,table)=>chooseConnection({kind:'catalog',choice,table}):undefined}/></Suspense>}
    {settingsInputs&&<details className="data-card data-disclosure settings-configured"><summary><Layers3 size={18}/><strong>{t("Серверные источники")} · {settingsInputs.configured.length}</strong></summary><label className="search"><ScanSearch size={16}/><input aria-label={t("Поиск по источникам")} value={configuredSearch} onChange={e=>{setConfiguredSearch(e.target.value);setConfiguredPage(0);}} placeholder={t("Поиск по источникам")}/></label>
     {configuredStorageKinds.length>1&&<StudioSelect label={t("Тип хранилища")} value={configuredStorageKinds.includes(configuredStorage)?configuredStorage:'all'} options={[{value:'all',label:t("Все источники")},...configuredStorageKinds.map(k=>({value:k,label:t(kindLabel[k]||k)}))]} onChange={value=>{setConfiguredStorage(value);setConfiguredPage(0);}}/>}
     <div className="settings-configured-list">{configuredMatches.slice(configuredSafePage*12,configuredSafePage*12+12).map(l=><div key={l.id} className="structure-row"><div><strong>{l.title}</strong><small>{l.id} · {t(kindLabel[l.kind]||l.kind)}</small></div><StudioButton className="secondary" disabled={!project} onClick={()=>chooseConnection({kind:'configured',choice:l.id})}>{t("Выбрать")}</StudioButton></div>)}</div>
     {configuredPageCount>1&&<div className="data-pagination"><StudioButton type="button" className="secondary" aria-label={t("Предыдущая страница")} disabled={configuredSafePage===0} onClick={()=>setConfiguredPage(configuredSafePage-1)}>←</StudioButton><span>{configuredSafePage+1} / {configuredPageCount}</span><StudioButton type="button" className="secondary" aria-label={t("Следующая страница")} disabled={configuredSafePage>=configuredPageCount-1} onClick={()=>setConfiguredPage(configuredSafePage+1)}>→</StudioButton></div>}
    </details>}
        <section className="data-card data-project-card data-project-settings"><details className="data-advanced"><summary><Settings2 size={16}/> {t("Настройки проекта → Рендер")}</summary><div className="renderer-active"><strong>{t("Активный:")} {renderLabel}</strong>{health?.adapter&&<small>{health.adapter}</small>}<span className="tag">{!healthOk?t("Нет подтверждения сервера"):health?.hardware_confirmed?t("Аппаратный GPU"):health?.software?t("Программный адаптер"):health?.gpu_available?t("GPU · аппаратность не подтверждена"):t("GPU недоступен")}</span></div><label className="field">{t("Рендер запросов")}<select id="renderer" aria-label={t("Рендерер")} value={renderer} onChange={e=>setRenderer(e.target.value as Renderer)}><option value="auto">{t("Авто (сервер)")}</option><option value="cpu">CPU</option><option value="gpu" disabled={!healthOk||health?.gpu_available!==true}>{health?.software?t("GPU (программный)"):health?.backend==="cuda"?"GPU (CUDA)":health?.backend==="gpu"?"GPU (wgpu)":"GPU"}</option></select></label>{healthOk&&health?.gpu_available!==true&&<small className="muted">{t("GPU выбирается при запуске контейнера.")}</small>}<StudioCheck label={t("Бумажный фон")} checked={paper} onChange={setPaper} switchControl/><SharedCompositeControls metaSpan={metaSpan} onMetaSpan={setMetaSpan} metaCaps={metaCaps} metaProblem={metaProblem} wmsWorkers={wmsWorkers} attribution={health?.attribution??undefined} mvtEnabled={vectorEnabled} renderer={renderer} prefix={prefix} previewLimit={previewLimit} maxLayers={health?.style_features?.max_shared_layers} layers={layers} mode={mapMode} onMode={mode=>{setOutputMode('png');setMapMode(mode);}} zoom={zoom} buffer={sharedBuffer} onBuffer={setSharedBuffer} priorities={sharedPriorities} onPriority={(id,v)=>setSharedPriorities(p=>({...p,[id]:v}))}/></details><StudioActionMenu label={t("Быстрые стили проекта")} icon={<Palette size={16}/>} items={[{label:t("Топография"),icon:<Palette size={15}/>,action:()=>{setLayers(ls=>ls.map(l=>l.style&&!['raster','hillshade'].includes(l.kind)&&(!effectiveProject||!sharedStyle(effectiveProject,l.id))?{...l,override:mergeBasicStyle(l.override??l.style,topoStyle(l))}:l));setMapDirty(true);setPaper(true);}},{label:t("Стили сервера"),icon:<RefreshCw size={13}/>,action:()=>{setLayers(ls=>ls.map(l=>effectiveProject&&sharedStyle(effectiveProject,l.id)?l:{...l,override:null}));setMapDirty(true);setPaper(false);}}]}/></section>

    <Suspense fallback={<DeferredStatus/>}><SearchSettings/></Suspense>
    {layers.some(l=>l.kind==='clickhouse'||l.kind==='geoparquet')&&<section className="data-card"><h2><Database size={18}/> {t("Хранилище исходных данных")}</h2><div className="renderer-active"><strong>{Array.from(new Set(layers.filter(l=>['postgis','clickhouse','geoparquet'].includes(l.kind)).map(l=>kindLabel[l.kind]||l.kind))).join(" · ")}</strong><small>{t("Хранилище выбирается при импорте исходного PBF; смена требует нового поколения данных.")}</small><small className="muted">{t("Не все отношения OSM отрисовываются; проверьте отчёт импорта.")}</small></div></section>}
    {project&&(!layers.some(l=>l.kind==='clickhouse'||l.kind==='geoparquet')||layers.some(l=>l.kind==='postgis'))&&<section className="data-card" id="source-render-mode"><h2><Database size={18}/> {t("Режим получения данных")}</h2><StudioSelect label={t("Кеширование карты")} help="cache" disabled={saving||unsaved||health?.public_viewer===true||!healthOk} value={directSql?"direct":"cached"} options={[{value:"cached",label:t("Кеш Tegola (по умолчанию)")},{value:"direct",label:t("Прямой SQL · без кеша")}]} onChange={value=>{void applyStructure({...project,direct_sql:value==="direct"}).catch(err=>setProjectNotice(String(err)));}}/><small className="muted">{t(directSql?"Запросы к PostGIS выполняются при рендере. Готовые изображения и исходные окна растров не кешируются. Старый кеш сохранён.":"Кеш Tegola используется для поддерживаемых векторных источников.")}</small></section>}
    {!directSql&&(!layers.some(l=>l.kind==='clickhouse'||l.kind==='geoparquet')||layers.some(l=>l.kind==='postgis'))&&<Suspense fallback={<DeferredStatus/>}><TegolaCachePanel key={prefix} previewActive={!!partialBinding} prefix={prefix} health={healthError?null:health} dirty={unsaved} currentRevision={revision} preparation={preparation} titles={tegolaTitles} onChanged={()=>{void refreshHealth();setRefreshEpoch(e=>e+1);}}/></Suspense>}
    <section className="data-card settings-style"><h2><Palette size={18}/> {t("Оформление и генерализация")}</h2>
      {(stylesEnabled||palettesEnabled)&&<StudioButton className="secondary" disabled={saving||dataDirty||styleDirty} onClick={()=>setStyleLibraryOpen(true)}><Palette size={16}/> {t("Стили и палитры проекта")}</StudioButton>}
      <details className="data-disclosure settings-layer-editor"><summary><SlidersHorizontal size={16}/> <strong>{t("Шаблоны и параметры слоя")}</strong></summary>
        <label className="field">{t("Слой")}<select aria-label={t("Слой для оформления")} value={selected??''} onChange={e=>selectLayer(e.target.value)}><option value="" disabled>{t("Выберите")}</option>{editorLayers.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label>
        <div className="settings-layer-content">{layerInspector}</div>
      </details>
    </section>
   </>:<>
    {project?<ProjectStructureEditor key={scope+':'+dataRevision} storeNavigation={storeNavigation} zoom={zoom} prefix={prefix} initial={mergeProjectLayers(effectiveProject!,layers)} mode="data" readOnly={saving||!healthOk||health?.public_viewer===true} connectionPick={sourcePick} onPickConsumed={()=>setSourcePick(null)} onVectorOptimize={openLiveCache} onOpenLayer={openDataLayer} onDirty={setDataDirty} onClose={()=>{}} onApply={applyStructure}/>:<><StoreExplorer navigation={storeNavigation} assets={[]} selectedPaths={new Set()} disabled uploadDisabled={!healthOk||health?.public_viewer===true} onAdd={()=>{}}/><section className="data-card"><h2>{t("Выберите проект")}</h2><p>{t("Создайте свой проект, чтобы подключать файлы и управлять слоями. Карта сервера доступна для просмотра.")}</p></section><StudioButton className="secondary" onClick={()=>go('settings')}><Settings2 size={16}/> {t("Открыть настройки")}</StudioButton></>}
    {project&&healthOk&&health?.public_viewer!==true&&<details className="data-card data-disclosure"><summary><Download size={16}/> <strong>{t("Скачать открытые данные")}</strong></summary><Suspense fallback={<DeferredStatus/>}><OnlineDataCatalog key={prefix} prefix={prefix} onReady={asset=>setSourcePick({kind:'asset',choice:asset.path,asset})}/></Suspense></details>}
    {project&&<section className="data-card data-terrain-section"><h2><Mountain size={18}/> {t("Рельеф")}</h2><button className="secondary" disabled={saving||unsaved} onClick={()=>{if(aggregateActive||obliqueActive)switchOutput('png');setMapTool('terrain');}}><Mountain size={16}/> {t("Создать рельеф")}</button></section>}
    {layers.length>0&&<details className="data-card data-layer-diagnostics data-disclosure"><summary><ScanSearch size={16}/> <strong>{t("Диагностика слоя")}</strong></summary><label className="field">{t("Слой")}<select aria-label={t("Слой для диагностики")} value={diagnosticLayer} onChange={e=>setDiagnosticLayer(e.target.value)}><option value="">{t("Выберите")}</option>{layers.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label>{diag&&<Suspense fallback={<DeferredStatus/>}><MetadataPanel key={'data-'+scope+'-'+diag.id} catalog={catalog} layer={diag} project={project} prefix={prefix} onGeometry={geometry_type=>patch(diag.id,{geometry_type})}/></Suspense>}</details>}

    {project&&<details className="data-card data-disclosure"><summary><Download size={16}/> <strong>{t("Экспорт и офлайн-кеш")}</strong></summary><Suspense fallback={<DeferredStatus/>}><MbtilesExportPanel key={prefix+':mbtiles-export'} prefix={prefix} revision={revision??null} disabled={saving||unsaved||loading||directSql||!!healthError} directSql={directSql} tegola={tegola} bounds={bounds} layerTitles={tegolaTitles}/></Suspense><Suspense fallback={<DeferredStatus/>}><VectorSnapshotPanel key={prefix+':offline-vector'} prefix={prefix} revision={revision??null} disabled={saving||unsaved||loading} layerIds={layers.filter(l=>l.kind==='postgis').map(l=>l.id)} layerTitles={Object.fromEntries(layers.filter(l=>l.kind==='postgis').map(l=>[l.id,l.title]))}/></Suspense></details>}

    {/* Immutable data snapshot belongs here. It is intentionally supplied by the isolated archive module. */}
   </>}
   </div>
  </main>:<div className={'workspace workspace-'+workspace+(workspace==='map'&&(!docks.layout.leftOpen?' left-collapsed':'')||'')+(workspace==='map'&&(!docks.layout.rightOpen?' right-collapsed':'')||'')} style={workspace==='map'?({'--dock-left':docks.effective.left+'px','--dock-right':docks.effective.right+'px'} as CSSProperties):undefined}>
   {drawer&&<button className="drawer-backdrop" aria-label={t("Закрыть панель")} onClick={()=>setDrawer(null)}/>}
   {workspace==='map'&&<div id="studio-dock-left" ref={leftDock} tabIndex={-1} role={docks.mobile&&drawer==='layers'?'dialog':undefined} aria-modal={docks.mobile&&drawer==='layers'?true:undefined} aria-labelledby={docks.mobile&&drawer==='layers'?'studio-left-heading':undefined} className={'left-dock'+(drawer==='layers'?' drawer-open':'')}><div className="drawer-heading"><strong id="studio-left-heading">{t("Слои карты")}</strong><button className="icon-btn" onClick={()=>setDrawer(null)} aria-label={t("Закрыть слои")}><X size={18}/></button></div><LayerTree drawingLayerIds={drawingLayerIds} prefix={prefix} diagnosticIssues={recoverSources?layerDiagnostics:undefined} vectorBadges={vectorBadges} projectNodes={effectiveProject?projectTree(mergeProjectLayers(effectiveProject,layers).nodes):undefined} editable={!!project&&!saving} onData={()=>go(project?'data':'settings')} onAddGroup={parent=>addNode('group',parent)} onAddLayer={parent=>addNode('layer',parent)} onEditNode={id=>editNode(id)} onNodeAction={nodeAction} onDropNode={dropNode} dragEnabled={!!project&&!saving&&!styleDirty} canOrder={scope?(id,delta)=>!!effectiveProject&&moveProjectLayer(effectiveProject,layers,id,delta)!==layers:undefined} layers={editorLayers} selected={selected} onSelect={selectLayer} canChooseTemplate={id=>!!editorLayers.find(l=>l.id===id&&l.style&&!['raster','hillshade'].includes(l.kind))&&(!effectiveProject||!sharedStyle(effectiveProject,id))} onChooseTemplate={id=>{if(selectLayer(id))setTemplateRequest(old=>({id,token:(old?.token??0)+1}));}} onPatch={patch} onOrder={order} onRefresh={()=>{if((mapDirty||styleDirty)&&!window.confirm(t("Обновить слои без сохранения изменений?")))return;void refreshLayers(true);void refreshHealth();}} onToggleMany={all} loading={loading} error={loadError} zoom={zoom}/></div>}
   {workspace==='map'&&docks.layout.leftOpen&&<DockSeparator side="left" width={docks.effective.left} onResize={n=>docks.resize('left',n)}/>}
   <main className={'map-main'+(workspace==='map'&&inspection.open?' has-object-panel':'')}><div className="map-viewport">{workspace==='map'&&<div className="map-output-switch" data-glass-host="" data-map-glass="output" role="group" aria-label={t("Выход карты")}><StudioGlass/>{obliqueActive?<><button type="button" className="secondary" aria-pressed={!live3d} onClick={()=>{if(live3d)setHome(liveView);setLive3d(false)}}>3D PNG</button><button type="button" className="secondary" aria-pressed={live3d} onClick={()=>{if(live3d)return;const v=mapRef.current?.currentView();if(isHome(v))setLiveView(v);else if(isHome(home))setLiveView(home);setLive3d(true)}}>{t("Live 3D")}</button><ObliqueControls camera={obliqueCamera} onChange={setObliqueCamera} live={live3d} layers={layers} prefix={prefix} revision={revision??undefined} currentProject={scope} onChooseProject={selectProject} onAttachOnlineImagery={project&&health?.public_viewer!==true?applyRegionalImagery:undefined} onlineImageryDisabled={!healthOk||saving||unsaved} getImageryBounds={()=>mapRef.current?.extent()??null} getView={()=>live3d?liveView:(mapRef.current?.currentView()??home)}/></>:<><button className="secondary" data-tool-help="png" title={t("Единый серверный PNG")} aria-pressed={!aggregateActive} onClick={()=>switchOutput('png')}>PNG</button><button className="secondary" data-tool-help="pbf" title={t("Единый PBF и JSON-стиль")} aria-pressed={aggregateActive} disabled={!!partialBinding} onClick={()=>switchOutput('pbf')}>PBF + JSON</button>{aggregateActive&&<button type="button" className="icon-btn" disabled={!aggregatePlan.style} aria-label={t("Скачать стиль JSON")} title={t("Скачать стиль JSON")} onClick={downloadAggregate}><Download size={16}/></button>}{aggregateActive&&pbfIssues.length>0&&<details className="pbf-limit-details"><summary title={t('Часть эффектов пропущена или упрощена в PBF. PNG сохраняет исходный стиль.')} aria-label={t('Ограничения PBF')+' · '+new Set(pbfIssues.map(i=>i.id)).size}>ⓘ <span className="pbf-limit-label">{t('Ограничения PBF')} · </span>{new Set(pbfIssues.map(i=>i.id)).size}</summary><div role="status"><p>{t('Часть эффектов пропущена или упрощена в PBF. PNG сохраняет исходный стиль.')}</p><ul>{pbfIssues.map((i,n)=><li key={i.id+':'+n}><strong>{i.title}</strong> · {t(pbfReason[i.reason]??i.reason)}</li>)}</ul></div></details>}</>}</div>}<MapCanvas paused={obliqueActive&&live3d} oblique={obliqueActive?renderCamera:undefined} prefetchEnabled={!directSql&&!obliqueActive&&workspace==='map'} aggregate={aggregateActive} aggregateStyle={aggregatePlan.style} onRaster={()=>switchOutput('png')} onSelectErrorLayer={workspace==='map'?selectLayer:undefined} onRetryRender={retryRenderDiagnostics} drawing={!obliqueActive&&drawing&&drawingSource?drawingSource.geometry:undefined} drawTool={drawTool} onDrawInvalid={()=>{setDrawing(false);setProjectNotice(t("Форма вырождена или выходит за карту. Измените точки."));}} onDraw={geometry=>{void appendDrawing({geometry,name:drawName,note:drawNote});}} onDrawCancel={()=>setDrawing(false)} metaSpan={partialBinding?1:metaSpan} recoverSources={recoverSources} operatorPreviewBinding={partialBinding} diagnosticFreshEpoch={diagnosticFreshEpoch} diagnosticGeneration={diagnosticIdentity} onTileDiagnostic={noteTileDiagnostic} inspect={!obliqueActive&&!partialBinding&&inspection.open&&!inspection.blocked} onInspect={inspection.hit} inspectedFeature={inspection.selected} inspectFit={inspection.mode==='table'} vector={!partialBinding&&!needsTegolaForPng&&mapMode==='vector'} vectorEnabled={!partialBinding&&vectorEnabled} single={sharedEnabled||needsTegolaForPng} singleReason={needsTegolaForPng?'':metaProblem||selection.reason} contours={sharedEnabled?null:contours} terrainPreview={sharedEnabled?null:terrainPreview} terrainOpacity={terrainOpacity} shared={metaProblem||needsTegolaForPng?null:shared} prefix={prefix} ref={mapRef} attribution={[health?.attribution,obliqueActive?onlineImageryCredit(project,renderCamera.imagery):''].filter(Boolean).join('; ')} layers={layers} renderer={renderer} paper={paper} home={home} homeReady={!!health} bounds={bounds} selecting={selecting} onSelect={b=>{setBounds(b);if(workspace==='map'&&mapExport)setDrawer('inspector');else openExport();}} onSelecting={setSelecting} onZoom={z=>{setZoom(z);setDiagnosticFreshEpoch(null);}} refreshEpoch={refreshEpoch} loading={loading} error={loadError}/>{obliqueActive&&live3d&&<Suspense fallback={<div className="maplibre-overlay">{t("Загрузка 3D геометрии…")}</div>}><LiveScene key={prefix} prefix={prefix} view={liveView} camera={renderCamera} layers={layers.filter(l=>l.visible).map(l=>l.id)} sourceMaxZoom={liveSourceZoomLimit(tegola,layers.filter(l=>l.visible&&l.opacity>0&&l.min_zoom<=Math.floor(liveView.zoom)&&l.max_zoom>=Math.floor(liveView.zoom)).map(l=>l.id),directSql)} onRegionChange={setLiveView}/></Suspense>}{aggregateActive&&!aggregatePlan.style&&(tegolaLoading?<div className="maplibre-blocked maplibre-overlay" role="status">{t("Загружаем PBF…")}</div>:<div className="maplibre-blocked maplibre-overlay" role="alert"><strong>{t("Векторный режим недоступен")}</strong><p>{aggregatePlan.reason}</p>{needsTegola&&<><StudioButton className="primary" disabled={!preparation.canPrepare} onClick={()=>void preparation.prepare()}>{t("Подготовить кеш Tegola")}</StudioButton><TegolaPlanDetails preparation={preparation} titles={tegolaTitles}/>{preparation.requiresConfirmation&&<StudioButton type="button" className="secondary" disabled={!preparation.canActivate} onClick={()=>void preparation.activate()}>{t('Подтвердить точность и активировать PNG')}</StudioButton>}</>}{useTegola&&<StudioButton className="secondary" onClick={()=>go('settings')}>{t(scope?"Настройки Tegola":"Создать или выбрать проект")}</StudioButton>}<button className="secondary" onClick={()=>switchOutput('png')}>{t('Вернуться к серверному PNG')}</button></div>)} {workspace==='map'&&project&&!aggregateActive&&!obliqueActive&&<DrawingToolbar canEnable={canEnableDrawing} onEnable={()=>void enableDrawing()} enabled={canDraw} busy={saving} selected={!!selected} source={drawingSource} drawing={drawing} pending={!!pendingDraw} onCreate={(title,type)=>void createDrawing(title,type)} onDraw={(tool='free')=>{setSelecting(false);setDrawTool(tool);setDrawing(true);}} onCancel={()=>setDrawing(false)} onRetry={()=>{if(pendingDraw)void appendDrawing(pendingDraw);}} name={drawName} note={drawNote} onName={setDrawName} onNote={setDrawNote}/>}
    {workspace==='map'&&!aggregateActive&&!obliqueActive&&needsTegolaForPng&&<aside className="tegola-map-preparation" aria-label={t('Кеш векторов · Tegola')}><strong>{t('Для этой карты требуется проверенное поколение Tegola.')}</strong><StudioButton className="primary" disabled={!preparation.canPrepare} onClick={()=>void preparation.prepare()}>{t('Подготовить кеш Tegola')}</StudioButton><TegolaPlanDetails preparation={preparation} titles={tegolaTitles}/>{preparation.requiresConfirmation&&<StudioButton type="button" className="secondary" disabled={!preparation.canActivate} onClick={()=>void preparation.activate()}>{t('Подтвердить точность и активировать PNG')}</StudioButton>}{!preparation.canPrepare&&!preparation.phase&&<StudioButton className="secondary" onClick={()=>go('settings')}>{t('Настройки Tegola')}</StudioButton>}</aside>}
    {partialBinding&&!aggregateActive&&workspace==='map'&&<aside className="tegola-map-preparation" role="status" aria-label={t('Частичный просмотр Tegola')}><strong>{t('Частичный просмотр Tegola')}</strong><small>{t('Исправные слои остаются на карте. Частичный просмотр нельзя публиковать или экспортировать.')}</small>{!!partialPreview?.issues.length&&<details><summary>{t('Ошибки подготовки')} · {partialPreview.issues.length}</summary><ul>{partialPreview.issues.map(i=><li key={i.id+':'+i.reason}><StudioButton className="text-button" onClick={()=>selectLayer(i.id)}>{tegolaTitles[i.id]??i.id}</StudioButton> <small>{t(tegolaReasonLabels[i.reason]??i.reason)} ({i.reason})</small></li>)}</ul></details>}<StudioButton type="button" className="secondary" disabled={!preparation.canPrepare} onClick={()=>void preparation.prepare()}>{t('Повторить проверку')}</StudioButton></aside>}{recoverSources&&!aggregateActive&&<RenderDiagnostics summary={renderDiagnosticSummary} layers={layers} onRetry={retryRenderDiagnostics} onSelect={selectLayer}/>}
    </div><div className="map-mobile-bottom">{workspace==="map"?<><StudioButton id="mobileToggle" className="secondary mobile-toggle" aria-label={t("Слои")} aria-controls="studio-dock-left" aria-expanded={drawer==='layers'} onClick={()=>setDrawer('layers')}><Layers3 size={17}/> {t("Слои")}</StudioButton><StudioButton className="primary mobile-toggle" aria-label={t("Инспектор")} aria-controls="studio-dock-right" aria-expanded={drawer==='inspector'} onClick={()=>setDrawer('inspector')}><Palette size={17}/> {t(mapExport?"Экспорт":"Стиль")}</StudioButton><StudioButton className="secondary" data-tool-help="inspect" aria-label={t("Объекты карты")} aria-pressed={inspection.open} disabled={aggregateActive||obliqueActive} title={aggregateActive||obliqueActive?t("Для выделения области, экспорта и рисования используйте PNG."):t("Объекты карты")} onClick={inspection.toggle}><ScanSearch size={17}/></StudioButton><button className="secondary" data-tool-help="terrain" aria-label={t("Рельеф карты")} onClick={()=>{if(aggregateActive||obliqueActive)switchOutput('png');setMapTool('terrain');}}><Mountain size={17}/></button><StudioButton className="secondary" data-tool-help="legend" aria-label={t("Условные знаки")} onClick={()=>setMapTool("legend")}><Layers3 size={17}/></StudioButton></>:<StudioButton className="primary mobile-toggle" aria-label={t("Инспектор")} aria-controls="studio-dock-right" aria-expanded={drawer==='inspector'} onClick={()=>setDrawer('inspector')}><Download size={17}/> {t("Экспорт")}</StudioButton>}</div>
   {workspace==="map"&&inspection.open&&!aggregateActive&&!obliqueActive&&<ObjectInspector model={inspection}/>}</main>
   {workspace==='map'&&docks.layout.rightOpen&&<DockSeparator side="right" width={docks.effective.right} onResize={n=>docks.resize('right',n)}/>}
   <div id="studio-dock-right" ref={rightDock} tabIndex={-1} role={docks.mobile&&drawer==='inspector'?'dialog':undefined} aria-modal={docks.mobile&&drawer==='inspector'?true:undefined} aria-labelledby={docks.mobile&&drawer==='inspector'?'studio-right-heading':undefined} className={'right-dock'+(drawer==='inspector'?' drawer-open':'')}>
    <div className="drawer-heading"><strong id="studio-right-heading">{workspace==="export"?t("Атлас"):mapExport?t("Экспорт карты"):t("Настройки карты")}</strong><StudioButton className="icon-btn" onClick={()=>setDrawer(null)} aria-label={t("Закрыть инспектор")}><X size={18}/></StudioButton></div>
    <div className="inspector-header">{workspace==="export"?<h2 className="export-pane-title">{t("Атлас")}</h2>:<div className="layer-inspector-title"><Palette size={16}/> <strong>{t(mapExport?"Экспорт карты":"Оформление слоя")}</strong><button className={"icon-btn "+(!mapExport?"mobile-map-export":"")} type="button" aria-label={t(mapExport?"Вернуться к стилю":"Создать тайлы и PNG")} title={t(mapExport?"Вернуться к стилю":"Создать тайлы и PNG")} onClick={()=>mapExport?setMapExport(false):openTechnical()}>{mapExport?<Palette size={16}/>:<Download size={16}/>}</button></div>}</div>
    <div className="inspector-scroll" role="tabpanel">
    {workspace==='export'||mapExport?<Suspense fallback={<DeferredStatus/>}><ExportPanel format={workspace==='export'?'sheet':'technical'} single={sharedEnabled} shared={shared} prefix={prefix} layers={layers} renderer={renderer} paper={paper} zoom={zoom} bounds={bounds} selecting={selecting} onBounds={setBounds} selectRegion={selectRegion} viewRegion={()=>{const b=mapRef.current?.extent();if(b)setBounds(b);}}/></Suspense>:layerInspector}
    </div>
   </div>
  </div>}
  {mapTool&&<dialog ref={toolDialog} className="project-structure-modal map-tool-dialog" aria-label={mapTool==="legend"?t("Условные знаки"):t("Рельеф карты")} onCancel={e=>{e.preventDefault();setMapTool(null);}}><header className="structure-header"><h2>{mapTool==="legend"?t("Условные знаки"):t("Рельеф карты")}</h2><StudioButton className="icon-btn" aria-label={t("Закрыть инструмент карты")} onClick={()=>setMapTool(null)}><X size={18}/></StudioButton></header><div className="structure-content">{mapTool==="legend"?<Suspense fallback={<DeferredStatus/>}><LegendPanel layers={layers} zoom={zoom} prefix={prefix}/></Suspense>:<Suspense fallback={<DeferredStatus/>}><TerrainPanel mapExtent={()=>mapRef.current?.extent()??null} selectedBounds={bounds} prefix={prefix} project={project} canCreate={!!project&&!saving&&!unsaved} onProjectApply={applyProjectTerrain} single={sharedEnabled} contours={contours} onContours={value=>{setContours(value);mapRef.current?.fitTerrain(value.extent);setMapTool(null);}} onClearContours={()=>setContours(null)} onFitContours={()=>{if(contours){mapRef.current?.fitTerrain(contours.extent);setMapTool(null);}}} preview={terrainPreview} opacity={terrainOpacity} onPreview={value=>{setTerrainPreview(value);mapRef.current?.fitTerrain(value.extent);setMapTool(null);}} onOpacity={setTerrainOpacity} onClear={()=>setTerrainPreview(null)} onFit={()=>{if(terrainPreview){mapRef.current?.fitTerrain(terrainPreview.extent);setMapTool(null);}}}/></Suspense>}</div></dialog>}
  {guide&&<Suspense fallback={<DeferredStatus hidden/>}><StudioGuide key={guide} initial={guide} scope={scope} context={{hasProject:!!project&&!saving,hasLayer:!!current,hasVector:!!current&&!['raster','hillshade'].includes(current.kind)&&!!(current.override??current.style)}} onClose={()=>closeGuide()} onOpen={openGuideTarget}/></Suspense>}
  {historyOpen&&scope&&revision&&<Suspense fallback={<DeferredStatus hidden/>}><ProjectHistory key={scope} prefix={prefix} onClose={()=>setHistoryOpen(false)} onRestored={reloadRestored}/></Suspense>}
  {assistantOpen&&<dialog className="project-ai-dialog" ref={assistantDialog} aria-label={t("ИИ · оформление проекта")} onCancel={e=>{e.preventDefault();setAssistantOpen(false)}}><header className="project-ai-dialog-head"><strong>{t("ИИ · оформление проекта")}</strong><StudioButton className="icon-btn" aria-label={t("Закрыть ИИ")} onClick={()=>setAssistantOpen(false)}><X size={18}/></StudioButton></header><div className="project-ai-dialog-scroll"><Suspense fallback={<p className="notice" role="status">{t("Загрузка ИИ-редактора…")}</p>}><AssistantPanel key={scope||"demo"} prefix={prefix} active={true} layers={layers} selected={selected} onPatch={patch} onProjectApply={applyAiProject} getMapVision={project?captureMapVision:undefined}/></Suspense></div></dialog>}
  {styleLibraryOpen&&effectiveProject&&<ProjectStyleLibrary draft={mergeProjectLayers(effectiveProject,layers)} layer={current} stylesEnabled={stylesEnabled} palettesEnabled={palettesEnabled} onChange={applyStyleResources} onClose={()=>setStyleLibraryOpen(false)}/>}
  {structure&&project&&<ProjectStructureEditor zoom={zoom} prefix={prefix} initial={mergeProjectLayers(effectiveProject!,layers)} mode="node" intent={structure} onClose={()=>setStructure(null)} onApply={applyStructure}/>}
  <footer className="statusbar"><span><Box size={13}/> {obliqueActive?(live3d?'Live 3D · GLB':renderCamera.blenderViewport&&['cycles','eevee'].includes(renderCamera.renderer??'')?'3D · '+t('Весь экран')+' · PNG':'3D · XYZ PNG · 256×256'):aggregateActive?'MapLibre GL · PBF + JSON':mapMode==='vector'?'MapLibre GL · MVT + PNG':'MapLibre GL · XYZ PNG · 256×256'} · EPSG:3857</span><span className="backend-label">{obliqueActive?'3D server':health?.software?t("Программный адаптер (не аппаратный GPU)"):health?.adapter||health?.backend||t("Адаптер не определён")}</span>{workspace!=='export'&&<span className="status-docs">WMS 1.1.1 / 1.3.0</span>}</footer>
 </div>;
}
