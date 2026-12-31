import {useTranslation} from '../../i18n';
const osm='© OpenStreetMap contributors (ODbL 1.0, https://www.openstreetmap.org/copyright)';
const demDisabled='; Рельеф отключен автоматически (ограничения области или согласия; см. manifest.json и лог импорта)';
export function MapAttribution({attribution}:{attribution:string}){
 const {t}=useTranslation();
 const compact=attribution.replace(demDisabled,'').trim();
 // Only shorten the exact stock notice. Preserve every unknown provider's credit.
 const stock=compact.startsWith(osm),rest=stock?compact.slice(osm.length).trim():compact;
 const copernicus=rest.startsWith("; produced using Copernicus WorldDEM-30");
 return <div className="map-attribution" aria-label={t("Источники карты")}>
 {stock?<><a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">© OpenStreetMap contributors</a>{rest&&(copernicus?<details className="map-credit-detail"><summary>Copernicus WorldDEM-30 © DLR / Airbus</summary><div>{rest.slice(2)}</div></details>:<span>{rest}</span>)}</>:compact}
 </div>
}
