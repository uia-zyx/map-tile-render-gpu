export type SearchProvider='nominatim'|'photon';
export type SearchMode='public'|'custom';
export type SearchStatus={enabled?:boolean;mode?:string;reason?:string;providers?:Partial<Record<SearchProvider,SearchMode|null>>;default_provider?:SearchProvider};
export const searchProviders:SearchProvider[]=['nominatim','photon'];
export const searchProviderNames:Record<SearchProvider,string>={nominatim:'Nominatim',photon:'Photon'};
const key='rustmap.place-search-provider';
export function savedSearchProvider():SearchProvider|null{try{const p=localStorage.getItem(key);return p==='nominatim'||p==='photon'?p:null}catch{return null}}
export function saveSearchProvider(p:SearchProvider){try{localStorage.setItem(key,p)}catch{}}
export function providerMode(s:SearchStatus|null,p:SearchProvider):SearchMode|null{
 const m=s?.providers?.[p]??(!s?.providers&&p==='nominatim'&&s?.enabled?s.mode:null);
 return m==='public'||m==='custom'?m:null;
}
export function preferredSearchProvider(s:SearchStatus|null):SearchProvider{
 return savedSearchProvider()??s?.default_provider??'nominatim';
}
