// Request-local optical Water profiles for projected Blender only. Fixed-point
// values mirror validated server presets; no saved project style is changed.
export const waterPresetNames=['calm','breeze','wind','coastal','offshore'] as const;
export type WaterPreset=typeof waterPresetNames[number];
export type WaterCoefficients={roughness:number;waves:number;shelfM:number;shallowMix:number};
export type WaterSettings={style:WaterPreset}|({style:'custom'}&WaterCoefficients);
export const waterPresets:Record<WaterPreset,WaterCoefficients>={
 calm:{roughness:8,waves:0,shelfM:520,shallowMix:100},
 breeze:{roughness:12,waves:32,shelfM:520,shallowMix:100},
 wind:{roughness:23,waves:100,shelfM:520,shallowMix:90},
 coastal:{roughness:18,waves:42,shelfM:1200,shallowMix:100},
 offshore:{roughness:22,waves:70,shelfM:0,shallowMix:0},
};
export const waterLabels:Record<WaterPreset|'custom'|'source',string>={
 source:'Материалы слоёв (без переопределения)',
 calm:'Штиль · зеркальная вода',
 breeze:'Лёгкий ветер',
 wind:'Сильный ветер · волны',
 coastal:'Прибрежная вода · широкий оптический градиент',
 offshore:'Открытая вода · без берегового оттенка',
 custom:'Свои настройки',
};
export function waterCoefficients(water:WaterSettings):WaterCoefficients{
 return water.style==='custom'?{roughness:water.roughness,waves:water.waves,shelfM:water.shelfM,shallowMix:water.shallowMix}:{...waterPresets[water.style]};
}
export function waterQuery(q:URLSearchParams,water?:WaterSettings){
 if(!water)return;
 q.set('water_style',water.style);
 if(water.style==='custom'){
  q.set('water_roughness',String(water.roughness));q.set('water_waves',String(water.waves));q.set('water_shelf_m',String(water.shelfM));q.set('water_shallow_mix',String(water.shallowMix));
 }
}
