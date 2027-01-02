import {failureCodes,failureMessage,type LayerIssue} from './renderDiagnosticsDomain';

// Render errors are a distinct contract from successful partial PNG receipts.
// Never retain or display server error strings, SQL, driver text or arbitrary IDs.
const otherCodes=['mesh_resource_budget','dem_clip_work_budget','raster_work_budget','lighting_work_budget','mesh_memory_unavailable','forest_proxy_memory_exhausted','geometry_budget','cuda_raster_budget','cuda_vertex_budget','cuda_driver_error','overlay_budget','collision_budget','label_budget','mask_budget','pattern_budget','road_budget','style_conflict','render_queue_full','render_queue_timeout','internal_error','invalid_request','timeout','unavailable','access_denied','not_found','conflict','body_limit'] as const;
export const renderCodes=[...failureCodes,...otherCodes] as const;
export type RenderCode=typeof renderCodes[number];
export const stages=['mesh_build','forest_instances','cpu_raster','geometry_lighting','source','vector_source','raster_source','scene_decode','mask_source','candidate_collect','road_geometry','road_finalize','geometry','base_raster','isolated_vector','raster_decode','shared_overlay','png_encode','validate_request','validate_style','validate_renderer','marker_asset','marker_layout','render_admission','composite_deadline'] as const;
export type RenderStage=typeof stages[number];
export type KnownRenderLayer={id:string;source_id?:string;table_id?:string};
export type RenderFailure={status:number;code:RenderCode|null;stage:RenderStage|null;layer_id:string|null;request_id:number|null;retryable:boolean;omitted_sources:LayerIssue[]};
const knownId=(value:unknown):value is string=>typeof value==='string'&&/^[A-Za-z0-9_-]{1,80}$/.test(value);
const inList=<T extends string>(list:readonly T[],value:unknown):value is T=>typeof value==='string'&&list.includes(value as T);
const requestId=(value:unknown):number|null=>typeof value==='number'&&Number.isSafeInteger(value)&&value>0?value:null;
const headerId=(header:string|null):number|null=>header&&/^[1-9][0-9]{0,15}$/.test(header)?requestId(Number(header)):null;
const object=(value:unknown):Record<string,unknown>=>value!==null&&typeof value==='object'&&!Array.isArray(value)?value as Record<string,unknown>:{};
export function parseRenderFailure(status:number,raw:unknown,header:string|null,layers:readonly KnownRenderLayer[],fallbackLayer?:string):RenderFailure{
 const p=object(raw),known=new Map(layers.map(l=>[l.id,l]));
 const layer=(v:unknown)=>knownId(v)&&known.has(v)?v:null;
 const code=inList(renderCodes,p.code)?p.code:null;
 const h=headerId(header),b=requestId(p.request_id);
 const id=header!==null?(h!==null&&(b===null||h===b)?h:null):b;
 const omitted:LayerIssue[]=[],seen=new Set<string>();
 if(Array.isArray(p.omitted_sources)&&p.omitted_sources.length<=128)for(const value of p.omitted_sources){
  const row=object(value),layerId=layer(row.layer_id);if(!layerId||!inList(failureCodes,row.code))continue;
  const knownLayer=known.get(layerId)!;
  const source=knownId(row.source_alias)&&(row.source_alias===knownLayer.source_id||row.source_alias===knownLayer.table_id)?row.source_alias:null;
  const mask=layer(row.mask_source_id),key=JSON.stringify([layerId,row.code,source,mask]);if(seen.has(key))continue;seen.add(key);
  omitted.push({layer_id:layerId,code:row.code,source_alias:source,mask_source_id:mask});
 }
 return {status:Number.isInteger(status)&&status>=100&&status<=599?status:0,code,stage:inList(stages,p.stage)?p.stage:null,layer_id:layer(p.layer_id)??layer(fallbackLayer),request_id:id,retryable:(status===503||status===504||status===429)&&code!==null&&p.retryable===true,omitted_sources:omitted};
}
const MAX_ERROR_BYTES=64*1024;
export async function boundedErrorJson(response:Response):Promise<unknown>{
 if(!response.headers.get('content-type')?.toLowerCase().includes('application/json'))return null;
 const length=response.headers.get('content-length');if(length!==null&&Number(length)>MAX_ERROR_BYTES)return null;
 if(!response.body)return null;
 const reader=response.body.getReader(),decoder=new TextDecoder();let size=0,text='';
 try{while(true){const {done,value}=await reader.read();if(done)break;size+=value.byteLength;if(size>MAX_ERROR_BYTES){void reader.cancel().catch(()=>{});return null;}text+=decoder.decode(value,{stream:true});}return JSON.parse(text+decoder.decode());}catch{return null;}finally{reader.releaseLock();}
}
export class RenderHttpError extends Error{
 constructor(readonly detail:RenderFailure){super('Render request failed');this.name='RenderHttpError';}
}
export async function renderHttpError(response:Response,layers:readonly KnownRenderLayer[],fallbackLayer?:string){
 return new RenderHttpError(parseRenderFailure(response.status,await boundedErrorJson(response),response.headers.get('x-map-request-id'),layers,fallbackLayer));
}
const messages:Record<RenderCode,string>={...failureMessage,mesh_resource_budget:'3D-сетка превышает доступный бюджет памяти.',dem_clip_work_budget:'Превышен бюджет обработки пересечений объектов с рельефом.',raster_work_budget:'Превышен бюджет работы растеризации 3D.',lighting_work_budget:'Превышен бюджет вычисления освещения 3D.',mesh_memory_unavailable:'Недостаточно свободной памяти для построения 3D-сетки.',forest_proxy_memory_exhausted:'Недостаточно памяти для всех физически моделируемых деревьев. Объекты не были скрыты; освободите память или выберите меньшую область.',geometry_budget:'Превышен лимит сложности геометрии.',cuda_raster_budget:'Превышен лимит работы CUDA. Приблизьте карту или уменьшите сложность слоёв.',cuda_vertex_budget:'Превышен лимит вершин CUDA.',cuda_driver_error:'Ошибка драйвера CUDA. Проверьте журнал сервера.',overlay_budget:'Превышен лимит наложений.',collision_budget:'Превышен лимит размещения объектов.',label_budget:'Превышен лимит подписей.',mask_budget:'Превышен лимит масок.',pattern_budget:'Превышен лимит текстур.',road_budget:'Превышен лимит дорожной геометрии.',style_conflict:'Настройки стиля несовместимы.',render_queue_full:'Очередь рендера заполнена.',render_queue_timeout:'Истекло время ожидания в очереди рендера.',internal_error:'Внутренняя ошибка рендера.',invalid_request:'Некорректный запрос рендера.',timeout:'Время отрисовки истекло.',unavailable:'Рендерер временно недоступен.',access_denied:'Доступ к рендеру запрещён.',not_found:'Ресурс рендера не найден.',conflict:'Конфликт настроек рендера.',body_limit:'Превышен размер запроса рендера.'};
export function renderFailureMessage(failure:RenderFailure){if(failure.code)return messages[failure.code];if(failure.status===422||failure.status===400)return 'Некорректный запрос рендера.';if(failure.status===504)return 'Время отрисовки истекло.';if(failure.status===503)return 'Рендерер временно недоступен.';return 'Не удалось отрисовать тайл.';}
export const stageMessages:Record<RenderStage,string>={mesh_build:'Построение 3D-сетки',forest_instances:'Размещение физических деревьев',cpu_raster:'Растеризация 3D на CPU',geometry_lighting:'Освещение 3D',source:'Источник данных',vector_source:'Векторный источник',raster_source:'Растровый источник',scene_decode:'Чтение геометрии',mask_source:'Источник маски',candidate_collect:'Подбор объектов',road_geometry:'Геометрия дорог',road_finalize:'Обработка дорог',geometry:'Геометрия',base_raster:'Растрирование',isolated_vector:'Векторный рендер',raster_decode:'Чтение растра',shared_overlay:'Наложение слоёв',png_encode:'Кодирование PNG',validate_request:'Проверка запроса',validate_style:'Проверка стиля',validate_renderer:'Проверка рендерера',marker_asset:'Ресурс знака',marker_layout:'Размещение знаков',render_admission:'Очередь рендера',composite_deadline:'Лимит времени рендера'};
