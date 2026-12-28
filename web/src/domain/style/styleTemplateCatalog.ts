/** Original, appearance-only cartographic palette catalog. No data fields or source assumptions. */
import type {Style,Rgba,SymbolShape} from '../types';
import type {TemplatePreset,TemplateGeometry} from './styleTemplateDomain';
export const templateCategories={basic:'Основные',transport:'Транспорт',buildings:'Здания и участки',vegetation:'Растительность',water:'Вода',boundaries:'Границы',terrain:'Рельеф',places:'Точки и объекты',thematic:'Тематические'} as const;
export type TemplateCategory=keyof typeof templateCategories;
const c=(hex:string,a=1):Rgba=>[parseInt(hex.slice(0,2),16)/255,parseInt(hex.slice(2,4),16)/255,parseInt(hex.slice(4,6),16)/255,a];
const base:Style={fill:c('cad9df',.75),stroke:c('354c54'),point:c('2563eb'),radius:5,width:1,generalize:true};
const make=(category:TemplateCategory,id:string,name:string,en:string,geometry:TemplateGeometry,paint:Partial<Style>):TemplatePreset=>({category,id,name,englishName:en,geometry,description:templateCategories[category],style:{...structuredClone(base),...paint}});
const road=(id:string,name:string,en:string,fill:string,caseColor:string,width:number,outer:number)=>make('transport',id,name,en,'line',{stroke:c(fill),width,casing:{color:c(caseColor),width:outer}});
const line=(group:TemplateCategory,id:string,name:string,en:string,hex:string,width:number,dash?:[number,number])=>make(group,id,name,en,'line',{stroke:c(hex),width,...(dash?{dash}:{})});
const area=(group:TemplateCategory,id:string,name:string,en:string,fill:string,stroke:string,width=.65,alpha=1)=>make(group,id,name,en,'polygon',{fill:c(fill,alpha),stroke:c(stroke),width});
const hatch=(group:TemplateCategory,id:string,name:string,en:string,fill:string,ink:string,angle:number,spacing:number)=>make(group,id,name,en,'polygon',{fill:c(fill,.85),stroke:c(ink),width:.7,hatch:{color:c(ink,.65),spacing,width:.8,angle}});
const marker=(group:TemplateCategory,id:string,name:string,en:string,hex:string,radius:number,shape:SymbolShape)=>make(group,id,name,en,'point',{point:c(hex),radius,symbol:{shape,anchor:'center'}});
export const catalogTemplates:TemplatePreset[]=[
 road('road-major','Основная дорога','Major road','ffce80','a26b35',4.2,5.7),
 road('road-minor','Местная дорога','Local road','fffffa','a19b92',2.4,3.8),
 road('road-alley','Улица','Street','ffffff','b5b9b8',1.8,2.7),
 road('road-express','Магистраль','Expressway','f2b974','795833',5.5,7.2),
 road('road-night','Дорога · тёмная карта','Road · dark map','b8a891','3d4149',3.3,4.6),
 line('transport','road-track','Грунтовая дорога','Unpaved road','a1815b',1.5,[5,3]),
 line('transport','road-path','Тропа','Trail','6e735c',1,[2,3]),
 line('transport','road-cycle','Веломаршрут','Cycle route','278b87',2,[5,3]),
 make('transport','rail','Железная дорога','Railway','line',{stroke:c('f4f1ea'),width:1.9,casing:{color:c('595753'),width:3.6},dash:[4,3]}),
 line('transport','transit','Маршрут транспорта','Transit route','7854ae',2.8),
 area('buildings','building-neutral','Здание · нейтральное','Building · neutral','b1aa9f','817b71',.7),
 area('buildings','building-dark','Здание · графит','Building · graphite','393e43','181b1e',.65),
 area('buildings','building-residential','Жилая территория','Residential area','f2e9da','d5c6ad',.7),
 area('buildings','building-industrial','Промышленная территория','Industrial area','dfdfe5','a9a7b3',.9),
 area('buildings','parcel','Земельный участок','Land parcel','fff5cf','b59d65',1,.4),
 hatch('buildings','building-planned','Планируемая застройка','Planned development','fff3db','a88b65',45,7),
 area('vegetation','forest','Лес','Forest','b7d5a5','719867',.65),
 area('vegetation','forest-dark','Лес · тёмная карта','Forest · dark map','354f43','496c52',.8),
 area('vegetation','park','Парк','Park','d1e5b7','91ae77',.6),
 area('vegetation','grass','Луг','Meadow','e6ebc6','b4bd91',.65),
 hatch('vegetation','orchard','Сад','Orchard','dceac9','8da773',90,8),
 area('vegetation','scrub','Кустарник','Scrub','c6d6a5','8d9c6d',.5),
 marker('vegetation','tree','Дерево','Tree','447e4f',4.5,'circle'),
 area('water','lake','Озеро','Lake','a7d6e5','5399ad',.8),
 area('water','water-dark','Вода · тёмная карта','Water · dark map','294f67','4b8297',.8),
 line('water','river','Река','River','55a5ca',2.5),
 line('water','stream','Ручей','Stream','72b8d2',1.2),
 line('water','intermittent','Временный водоток','Intermittent stream','6aacc6',1.2,[3,3]),
 hatch('water','wetland','Болото','Wetland','e3eee0','78a9c1',90,6),
 line('boundaries','national','Граница территории','Territorial boundary','8b5573',2.3,[10,4]),
 line('boundaries','regional','Региональная граница','Regional boundary','8b7b9b',1.6,[6,3]),
 line('boundaries','district','Граница района','District boundary','9b8f82',1.1,[3,3]),
 line('boundaries','parcel-line','Граница участка','Parcel boundary','82775f',.9),
 area('boundaries','region-outline','Область · контур','Area · outline','ffffff','794c9a',1.7,0),
 line('terrain','contour-minor','Горизонталь','Contour','ae865c',.85),
 line('terrain','contour-index','Основная горизонталь','Index contour','8f6440',1.65),
 line('terrain','contour-aux','Дополнительная горизонталь','Supplementary contour','b99873',.9,[4,3]),
 hatch('terrain','slope','Склон','Slope','f2e6d4','b69b76',45,5),
 area('terrain','sand','Песок','Sand','f2e4bb','d5bf89',.55),
 marker('terrain','spot','Отметка высоты','Spot elevation','55504a',2.7,'circle'),
 marker('places','place-small','Малый населённый пункт','Small settlement','4b5053',3,'circle'),
 marker('places','place-large','Крупный населённый пункт','Large settlement','262b31',6,'circle'),
 marker('places','station','Станция','Station','3e5267',5,'square'),
 marker('places','facility','Объект инфраструктуры','Infrastructure','52616a',5,'diamond'),
 marker('places','service','Сервисная точка','Service point','bd7542',5,'square'),
 marker('places','waypoint','Ориентир','Waypoint','b0773e',5.5,'triangle'),
 marker('thematic','sample','Точка наблюдения','Observation point','3a8196',5.5,'diamond'),
 marker('thematic','attention','Акцент','Highlight','cb6249',7,'circle'),
 marker('thematic','small-neutral','Нейтральная точка','Neutral point','687780',3,'circle'),
 area('thematic','area-cold','Зона · холодная','Zone · cool','80b9df','3776a5',1,.45),
 area('thematic','area-warm','Зона · тёплая','Zone · warm','efba77','af743b',1,.45),
 hatch('thematic','overlap','Зона пересечения','Overlap area','eadcf4','866ba5',45,8),
 line('thematic','route','Выделенный маршрут','Highlighted route','bc557c',3.2),
 line('thematic','guide','Вспомогательная линия','Guide line','7b909a',1.4,[4,4]),
];
