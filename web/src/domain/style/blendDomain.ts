import type {BlendMode} from '../types';
export const blendChoices: ReadonlyArray<{value:BlendMode;title:string;description:string}>=[
 {value:'normal',title:'Обычное',description:'Цвет слоя накладывается поверх нижних слоёв.'},
 {value:'multiply',title:'Умножение',description:'Затемняет карту, сохраняя цветовую основу. Подходит для отмывки рельефа.'},
 {value:'screen',title:'Осветление',description:'Осветляет нижние слои; тёмные участки почти не изменяются.'},
 {value:'overlay',title:'Перекрытие (Overlay)',description:'Усиливает контраст светлых и тёмных участков карты.'},
 {value:'soft-light',title:'Мягкий свет',description:'Мягко добавляет объём и контраст, без резкого затемнения.'},
 {value:'darken',title:'Темнее',description:'Выбирает более тёмные значения цветовых каналов.'},
 {value:'lighten',title:'Светлее',description:'Выбирает более светлые значения цветовых каналов.'},
 {value:'color-dodge',title:'Осветление основы',description:'Увеличивает яркость нижнего слоя.'},
 {value:'color-burn',title:'Затемнение основы',description:'Усиливает затемнение нижнего слоя.'},
 {value:'hard-light',title:'Жёсткий свет',description:'Сильно усиливает контраст по цвету верхнего слоя.'},
 {value:'difference',title:'Разница',description:'Показывает абсолютную разницу цветовых каналов.'},
 {value:'exclusion',title:'Исключение',description:'Мягкая визуальная разница цветов.'},
 {value:'hue',title:'Цветовой тон',description:'Переносит тон, сохраняя светимость и насыщенность основы.'},
 {value:'saturation',title:'Насыщенность',description:'Переносит насыщенность, сохраняя тон и светимость основы.'},
 {value:'color',title:'Цвет',description:'Переносит тон и насыщенность, сохраняя светимость основы.'},
 {value:'luminosity',title:'Светимость',description:'Переносит светимость, сохраняя тон и насыщенность основы.'},
];
export function isBlendMode(v:unknown):v is BlendMode{return typeof v==='string'&&blendChoices.some(c=>c.value===v);}
export function normalizeBlendMode(v:unknown):BlendMode{return isBlendMode(v)?v:'normal';}
