import {Info} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {searchProviderNames,type SearchProvider,type SearchMode} from './placeSearchServices';
/** Keep operational and provider guidance available without taking map space. */
export function SearchProviderInfo({provider,mode,setup=false}:{provider:SearchProvider;mode:SearchMode|null;setup?:boolean}){
 const {t}=useTranslation();
 const photon=provider==='photon';
 const policy=photon?'https://github.com/komoot/photon#demo-server':'https://operations.osmfoundation.org/policies/nominatim/';
 const privacy=mode==='public'?(photon?t('Демо: только редкие ручные запросы (10 в сутки, интервал 60 с).')+' '+t('Не вводите личные данные.'):t('Только ручной поиск, до 1 запроса/с на приложение. Не вводите личные данные.')):t('Запрос передаётся настроенному сервису. Не вводите конфиденциальные данные.');
 return <details className="search-provider-info"><summary aria-label={t('Информация о провайдере')} title={privacy}><Info size={15}/></summary><div className="search-provider-info-body"><strong>{searchProviderNames[provider]}</strong><p>{privacy}</p>
 {setup&&<><p><code>{photon?'MAP_PHOTON_ENDPOINT':'MAP_NOMINATIM_ENDPOINT'}</code></p><p><code>{photon?'MAP_PHOTON_PUBLIC=1':'MAP_NOMINATIM_PUBLIC=1'}</code></p><p>{t('Для интенсивной работы подключите свой или авторизованный API в .env.local и перезапустите сервер.')}</p></>}
 <a href={policy} target="_blank" rel="noreferrer">{t(photon?'Правила Photon':'Правила Nominatim')}</a> · <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">© OpenStreetMap contributors</a></div></details>
}
