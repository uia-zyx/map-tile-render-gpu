import {useEffect,useState} from 'react';
import {Search} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {StudioSelect} from '../layout/StudioGlassControls';
import {SearchProviderInfo} from '../map/SearchProviderInfo';
import {providerMode,preferredSearchProvider,saveSearchProvider,searchProviders,searchProviderNames,type SearchStatus,type SearchProvider} from '../map/placeSearchServices';
export function SearchSettings(){
 const {t}=useTranslation();
 const [status,setStatus]=useState<SearchStatus|null>(null),[selected,setSelected]=useState<SearchProvider>(()=>preferredSearchProvider(null)),[open,setOpen]=useState(false);
 useEffect(()=>{const ctrl=new AbortController();fetch('/search/places/status',{cache:'no-store',signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(s=>{if(!ctrl.signal.aborted){setStatus(s);setSelected(preferredSearchProvider(s));}}).catch(()=>{});return()=>ctrl.abort()},[]);
 return <section className="data-card"><details className="data-disclosure" onToggle={e=>setOpen(e.currentTarget.open)}><summary><Search size={18}/><strong>{t("Поиск адресов и мест")}</strong><span className="tag">{searchProviderNames[selected]}</span></summary>
 {open&&<div className="search-settings-row"><StudioSelect label={t("Сервис поиска")} value={selected} options={searchProviders.map(p=>({value:p,label:searchProviderNames[p]}))} onChange={v=>{if(v==='nominatim'||v==='photon'){saveSearchProvider(v);setSelected(v)}}}/><SearchProviderInfo provider={selected} mode={providerMode(status,selected)} setup/></div>}
 </details></section>
}
