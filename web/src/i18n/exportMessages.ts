/** Keep in-flight export/terrain feedback live across language switches. */
export type LocalText=string|{key:string;values:Record<string,string|number>};
export type LocalTranslator=(key:string,values?:Record<string,string|number>)=>string;
export function localText(t:LocalTranslator,message:LocalText,language:'ru'|'en'='ru'):string{
 return typeof message==='string'?serverDiagnostic(t(message),language):t(message.key,Object.fromEntries(Object.entries(message.values).map(([k,v])=>[k,k==='detail'&&typeof v==='string'?serverDiagnostic(t(v),language):v])));
}

/** These are renderer-owned diagnostic phrases, not project names or geographic data.
 * Preserve all unrecognized server text verbatim for troubleshooting.
 */
const serverPhrases:readonly [string,string][]=[
 ['DEM requires one numeric elevation band in unscaled metres, not ordinary imagery','ЦМР должна содержать один числовой канал высот в метрах без масштабирования, а не обычное изображение'],
 ['DEM import requires a GeoTIFF filename and explicit units=metres','Для импорта ЦМР нужен GeoTIFF и явное подтверждение высот в метрах'],
 ['DEM exceeds 32 MiB upload limit','Файл ЦМР превышает лимит 32 МиБ'],
 ['DEM must cover one bounded local UTM neighborhood','ЦМР должна находиться в пределах одной локальной области UTM'],
 ['DEM outside local UTM latitude range','ЦМР находится вне допустимых широт UTM'],
 ['DEM must contain 3x3 to 1000000 cells; prepare smaller local raster','ЦМР должна содержать от 3×3 до 1 000 000 ячеек; подготовьте меньший растр'],
 ['single-band georeferenced GeoTIFF with known CRS required','Нужен одноканальный геопривязанный GeoTIFF с известной CRS'],
 ['DEM elevation must be unscaled numeric metres','Высоты ЦМР должны быть числовыми, в метрах и без масштабирования'],
 ['DEM elevations outside supported terrestrial metre range or invalid nodata','Высоты выходят за допустимый диапазон или неверно задано NoData'],
 ['DEM contains no valid elevation samples','ЦМР не содержит допустимых высот'],
 ['unsupported DEM mask; use an explicit nodata value','Маска ЦМР не поддерживается; задайте явное значение NoData'],
 ['not a physical GeoTIFF','Файл не является физическим GeoTIFF'],
 ['derived data exceeds project geometry or file limits, or is empty','Производные данные пусты или превышают лимиты геометрии или файлов проекта'],
 ['terrain processor busy','Процессор рельефа занят, повторите позже'],
 ['unknown project DEM','Модель высот не найдена в текущем проекте'],
 ['terrain processing timed out','Время расчёта рельефа истекло'],
 ['project data limit or asset conflict; no file was overwritten','Лимит данных проекта или конфликт файлов, ни один файл не перезаписан'],

 ['Soviet-inspired layout adapted to WGS 84 / UTM; not an indexed SK-42 or GSK-2011 series.','Советское оформление адаптировано к WGS 84 / UTM; это не серия разграфки СК-42 или ГСК-2011.'],
 ['Civilian layout with explicitly selected CRS; not an official product.','Оформление с выбранной CRS; не официальный картографический продукт.'],
 ['Soviet-inspired layout adapted to WGS 84 / UTM outside registered SK-42 coverage; not an indexed SK-42 or GSK-2011 series.','Советское оформление адаптировано к WGS 84 / UTM вне зарегистрированного охвата СК-42; это не серия разграфки СК-42 или ГСК-2011.'],
 ['European metric layout adapted to WGS 84 / UTM outside registered ETRS89 coverage.','Европейское метрическое оформление адаптировано к WGS 84 / UTM вне зарегистрированного охвата ETRS89.'],
 ['Civilian layout inspired by USGS; not an official USGS map.','Оформление по мотивам USGS; не официальная карта USGS.'],
 ['USGS-inspired layout adapted to WGS 84 / UTM outside NAD83 coverage; not an official USGS map.','Оформление по мотивам USGS адаптировано к WGS 84 / UTM вне охвата NAD83; не официальная карта USGS.'],
 ['Custom metric extent; not an official 7.5-minute quadrangle.','Произвольная метрическая область; не официальный квадрангл 7,5′.'],
 ['Custom metric extent; not indexed series.','Произвольная метрическая область; не лист серии разграфки.'],
 ['Generic European metric layout; no single national sheet grid is claimed.','Универсальное европейское метрическое оформление; без заявления о соответствии национальной разграфке.'],
 ['Projected bounding rectangle of selected extent; must fit a single valid projection zone.','Проецированный прямоугольник выбранной области должен помещаться в одной допустимой зоне.'],
 ['Choose exact CRS or family/zone, not both','Выберите точную CRS или семейство/зону, но не оба варианта одновременно'],
 ['Projection family does not match sheet template','Семейство проекции не соответствует шаблону листа'],
 ['Centre is outside the registered projection area','Центр находится вне зарегистрированной области проекции'],
 ['Selected rectangle crosses the registered projection extent','Выбранный прямоугольник пересекает зарегистрированную границу проекции'],
 ['Selected rectangle crosses the nominal 6-degree zone boundary','Выбранный прямоугольник пересекает границу шестиградусной зоны'],
 ['Invalid projected map bounds','Некорректные границы проецированной карты'],
 ['Series extent does not fit at usable physical DPI; increase pixels or choose custom extent','Лист серии не помещается при допустимом физическом DPI; увеличьте разрешение или выберите произвольную область'],
 ['Indexed sheet does not fit the requested page dimensions','Лист разграфки не помещается в запрошенный размер страницы'],
 ['Unsupported projected EPSG CRS','Проецированная CRS EPSG не поддерживается']
];
export function serverDiagnostic(value:string,language:'ru'|'en'):string{
 if(language==='en')return value.replaceAll('Civilian layout with explicitly selected CRS; not an official product.','Layout with explicitly selected CRS; not an official product.').replaceAll('Civilian layout inspired by USGS; not an official USGS map.','Layout inspired by USGS; not an official USGS map.');
 let translated=value;
 for(const [en,ru] of serverPhrases)translated=translated.replaceAll(en,ru);
 return translated.replace(/Actual print DPI reduced to (\d+) to preserve the indexed extent and exact scale\./g,'Фактический DPI снижен до $1 для сохранения границ листа и точного масштаба.')
 .replace(/Native source needs (\d+) tiles, limit (\d+); choose a smaller extent/g,'Нативному источнику нужно тайлов: $1, лимит: $2; уменьшите область');
}
