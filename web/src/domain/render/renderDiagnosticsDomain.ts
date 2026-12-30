/** Bounded, structured diagnostic receipts, never render raw driver text. */
export const failureCodes=['connection_unavailable','query_timeout','missing_relation','invalid_filter','feature_budget','tegola_source_invalid','tegola_coverage','tegola_style','tegola_permission_denied','raster_unavailable','raster_empty','raster_timeout','raster_bands_unavailable'] as const;
export type SourceFailureCode=typeof failureCodes[number];
export type LayerIssue={layer_id:string;source_alias:string|null;code:SourceFailureCode;mask_source_id:string|null;reason?:string};
export type DiagnosticReport={tile:{z:number;x:number;y:number};requested:number;rendered:number;issues:LayerIssue[];all_failed:boolean};
export type TileDiagnostic={receipt?:DiagnosticReport,observed:number;zoom?:number};
export const DIAGNOSTIC_TTL=60_000,MAX_DIAGNOSTIC_TILES=128;
const id=(v:unknown):v is string=>typeof v==='string'&&/^[A-Za-z0-9_-]{1,80}$/.test(v);
const count=(v:unknown,max:number):v is number=>Number.isSafeInteger(v)&&typeof v==='number'&&v>=0&&v<=max;
export function receiptId(raw:unknown):string|null{return typeof raw==='string'&&/^[0-9a-f]{32}$/.test(raw)?raw:null;}
export function parseDiagnosticReport(raw:unknown,knownLayers:readonly string[]):DiagnosticReport|null{
 if(!raw||typeof raw!=='object')return null;const p=raw as Record<string,unknown>,tile=p.tile as Record<string,unknown>|null;
 if(!tile||!count(tile.z,22)||!count(tile.x,2**tile.z-1)||!count(tile.y,2**tile.z-1)||!count(p.requested,128)||p.requested<1||!count(p.rendered,128)||!Array.isArray(p.issues)||p.issues.length===0||p.rendered+p.issues.length!==p.requested||p.all_failed!==(p.rendered===0))return null;
 const known=new Set(knownLayers),seen=new Set<string>(),issues:LayerIssue[]=[];
 for(const row of p.issues){if(!row||typeof row!=='object'||!id(row.layer_id)||!known.has(row.layer_id)||seen.has(row.layer_id)||!failureCodes.includes(row.code)||!(row.source_alias===null||id(row.source_alias))||!(row.mask_source_id===null||id(row.mask_source_id)&&known.has(row.mask_source_id))||!(row.reason===undefined||id(row.reason)))return null;seen.add(row.layer_id);issues.push({layer_id:row.layer_id,source_alias:row.source_alias,code:row.code,mask_source_id:row.mask_source_id,...(row.reason===undefined?{}:{reason:row.reason})});}
 return {tile:{z:tile.z,x:tile.x,y:tile.y},requested:p.requested,rendered:p.rendered,issues,all_failed:p.all_failed};
}
export type DiagnosticMap=ReadonlyMap<string,TileDiagnostic>;
export function noteDiagnostic(previous:DiagnosticMap,key:string,data:DiagnosticReport|null|undefined,now=Date.now(),zoom?:number):DiagnosticMap{
 // Receipt expiry on the server never makes a cached partial image complete.
 // Keep bounded tile markers until the image is replaced or source refreshed.
 if(data===null&&!previous.has(key))return previous;
 const result=new Map(previous);result.delete(key);
 // null means a complete PNG recovered; undefined means a partial PNG with
 // an unavailable/expired receipt and must never be shown as healthy.
 if(data!==null)result.set(key,{receipt:data,observed:now,zoom:data?.tile.z??zoom});while(result.size>MAX_DIAGNOSTIC_TILES)result.delete(result.keys().next().value!);return result;
}
/** Diagnostics belong to one exact composite source generation. A receipt
 * can finish between a new React commit and disposal of its previous tile.
 * Accumulate the latest update per tile and publish once per animation frame;
 * stale completions must not repopulate the new generation's warnings. */
export type DiagnosticUpdate={key:string;receipt:DiagnosticReport|null|undefined;observed:number;zoom:number};
export type DiagnosticGeneration={identity:string;reports:DiagnosticMap};
let diagnosticSerial=0;
export function newDiagnosticGeneration():string{return String(++diagnosticSerial);}
export type DiagnosticBatch={identity:string;updates:ReadonlyMap<string,DiagnosticUpdate>};
const EMPTY_DIAGNOSTICS:DiagnosticMap=new Map();
export function diagnosticsFor(state:DiagnosticGeneration,identity:string):DiagnosticMap{return state.identity===identity?state.reports:EMPTY_DIAGNOSTICS;}
export function mergeDiagnosticBatch(state:DiagnosticGeneration,identity:string,batch:DiagnosticBatch):DiagnosticGeneration{
 if(batch.identity!==identity)return state;
 const previous=diagnosticsFor(state,identity);let result=previous;
 for(const update of batch.updates.values())result=noteDiagnostic(result,update.key,update.receipt,update.observed,update.zoom);
 if(result===previous&&state.identity===identity)return state;
 if(result.size===0&&state.identity!==identity)return state;
 return {identity,reports:result};
}
export function summarizeDiagnostics(reports:DiagnosticMap,active:readonly string[],now=Date.now(),zoom?:number){
 const layers=new Map<string,LayerIssue[]>(),known=new Set(active);let partialTiles=0,allFailedTiles=0,unknownTiles=0,expiredTiles=0;
 for(const {receipt,observed,zoom:tileZoom} of reports.values()){
  if(zoom!==undefined&&tileZoom!==undefined&&zoom!==tileZoom)continue;
  if(!receipt){partialTiles++;unknownTiles++;if(now-observed>=DIAGNOSTIC_TTL)expiredTiles++;continue;}
  const issues=receipt.issues.filter(i=>known.has(i.layer_id));if(!issues.length)continue;partialTiles++;if(now-observed>=DIAGNOSTIC_TTL)expiredTiles++;if(receipt.all_failed)allFailedTiles++;
  for(const issue of issues){const list=layers.get(issue.layer_id)??[];if(!list.some(i=>i.code===issue.code&&i.source_alias===issue.source_alias&&i.mask_source_id===issue.mask_source_id&&i.reason===issue.reason))list.push(issue);layers.set(issue.layer_id,list);}
 }
 return {layers,partialTiles,allFailedTiles,unknownTiles,expiredTiles};
}
export const failureMessage:Record<SourceFailureCode,string>={connection_unavailable:'Источник данных недоступен. Проверьте подключение.',query_timeout:'Источник не ответил вовремя. Повторите запрос.',missing_relation:'Таблица или колонка геометрии не найдена. Проверьте источник слоя.',invalid_filter:'Фильтр не соответствует полям источника. Проверьте условия.',feature_budget:'Слишком много объектов для этого масштаба. Приблизьте карту или сузьте фильтр.',tegola_source_invalid:'Tegola отклонил геометрию, атрибуты или целостность кэша группы. Проверьте источник и подготовьте кэш заново.',tegola_coverage:'Исходный векторный тайл не покрывает область поиска слоя. Проверьте масштаб и буфер.',tegola_style:'Настройки слоя не соответствуют исходным полям или профилю Tegola. Повторно проверьте совместимость.',tegola_permission_denied:'У роли PostgreSQL нет прав чтения источника. Проверьте разрешения подключения.',raster_unavailable:'Файл растрового источника недоступен. Проверьте подключение к хранилищу.',raster_empty:'Файл растрового источника пуст. Восстановите данные.',raster_timeout:'Растровый источник не обработан вовремя. Повторите запрос.',raster_bands_unavailable:'Каналы растра недоступны. Проверьте номера каналов.'};
