import {useEffect,useState} from 'react';
import {Search} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {StudioSelect} from '../layout/StudioGlassControls';
import {providerMode,preferredSearchProvider,saveSearchProvider,searchProviders,searchProviderNames,type SearchStatus,type SearchProvider} from '../map/placeSearchServices';
export function SearchSettings(){
 const {t}=useTranslation();
 const [status,setStatus]=useState<SearchStatus|null>(null),[selected,setSelected]=useState<SearchProvider>(()=>preferredSearchProvider(null)),[loaded,setLoaded]=useState(false),[open,setOpen]=useState(false);
 useEffect(()=>{const ctrl=new AbortController();fetch('/search/places/status',{cache:'no-store',signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(s=>{if(!ctrl.signal.aborted){setStatus(s);setSelected(preferredSearchProvider(s));setLoaded(true)}}).catch(()=>{if(!ctrl.signal.aborted)setLoaded(true)});return()=>ctrl.abort()},[]);
 return <section className="data-card"><details className="data-disclosure" onToggle={e=>setOpen(e.currentTarget.open)}><summary><Search size={18}/><strong>{t("Поиск адресов и мест")}</strong><span className="tag">{loaded?(providerMode(status,selected)?searchProviderNames[selected]:t("Не настроен")):t("Загрузка…")}</span></summary>
 {open&&<><StudioSelect label={t("Сервис поиска")} value={selected} options={searchProviders.map(p=>({value:p,label:searchProviderNames[p]+' · '+t(providerMode(status,p)?'Доступен':'Не подключён')}))} onChange={v=>{if(v==='nominatim'||v==='photon'){saveSearchProvider(v);setSelected(v)}}}/>
 {status?.reason==='public_viewer'?<p>{t("Поиск недоступен в публичном просмотре")}</p>:<>
 <p className="muted">{t("Выбор сохраняется в браузере. Запрос отправляется выбранному сервису только по кнопке поиска.")}</p>
 <div className="structure-row"><div><strong>Nominatim · OpenStreetMap</strong><small>https://nominatim.openstreetmap.org/search</small><small>{t("Для локального публичного поиска после чтения правил")} <code>MAP_NOMINATIM_PUBLIC=1</code></small><small>{t("Свой сервер")}: <code>MAP_NOMINATIM_ENDPOINT</code></small></div><a href="https://operations.osmfoundation.org/policies/nominatim/" target="_blank" rel="noreferrer">{t("Правила Nominatim")}</a></div>
 <div className="structure-row"><div><strong>Photon · OpenStreetMap</strong><small>https://photon.komoot.io/api/</small><small>{t("Демо: только редкие ручные запросы (10 в сутки, интервал 60 с).")} <code>MAP_PHOTON_PUBLIC=1</code></small><small>{t("Свой сервер")}: <code>MAP_PHOTON_ENDPOINT</code></small></div><a href="https://github.com/komoot/photon#demo-server" target="_blank" rel="noreferrer">{t("Правила Photon")}</a></div>
 <p className="muted">{t("Для интенсивной работы подключите свой или авторизованный API в .env.local и перезапустите сервер.")}</p>
 </>}
 </>}</details></section>
}
