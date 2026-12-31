// Contract shared with engine/oblique_raster.rs::Lighting. The new presets
// are directional sunlight in a fixed geographic frame, not image filters.
export const solarPresets=['day','bright','dawn','sunset','night'] as const;
export type SolarPreset=typeof solarPresets[number];
export const solarLabels:Record<SolarPreset,string>={day:'День',bright:'Яркое солнце',dawn:'Рассвет',sunset:'Закат',night:'Ночь'};
type RGB=readonly [number,number,number];
type SolarProfile={enu:RGB;direct:RGB;intensity:number;ambient:number;sky:number;skyLight:number;ground:number;overcast:number;exposure:number;cloudLight:RGB;cloudShade:RGB};
// ENU -> glTF east/up/negative north. New sun elevations and linear direct
// colors intentionally match the native PNG profiles (75°,20°,18°).
const originalDay:RGB=[-.48,-.37,.794];
export const solarProfiles:Record<SolarPreset,SolarProfile>={
 day:{enu:originalDay,direct:[1,.791,.565],intensity:2.4,ambient:2,sky:0xbfcfdb,skyLight:0xf2f9ff,ground:0x968878,overcast:0xc2c9cd,exposure:1.15,cloudLight:[1.12,1.061,.942],cloudShade:[.066,.112,.171]},
 bright:{enu:[0,-.2588190451025207,.9659258262890683],direct:[1,.99,.94],intensity:2.65,ambient:1.85,sky:0xacc9e6,skyLight:0xe6f2ff,ground:0xa09b91,overcast:0xc4d1de,exposure:1.13,cloudLight:[1.16,1.148,1.09],cloudShade:[.073,.122,.181]},
 dawn:{enu:[.9076733711903687,.24321034680169396,.3420201433256687],direct:[1,.67,.40],intensity:1.65,ambient:1.35,sky:0xd9baa9,skyLight:0xaec4e9,ground:0x9b827a,overcast:0xb6b8cf,exposure:1.11,cloudLight:[1.10,.737,.44],cloudShade:[.083,.113,.205]},
 sunset:{enu:[-.9186500513499989,-.2461515393860416,.3090169943749474],direct:[1,.48,.23],intensity:1.45,ambient:1.12,sky:0xc19289,skyLight:0x9baed9,ground:0x8c716a,overcast:0xa8a7bd,exposure:1.10,cloudLight:[1.06,.509,.244],cloudShade:[.067,.080,.165]},
 night:{enu:originalDay,direct:[.31,.49,1],intensity:.55,ambient:.45,sky:0x0b1626,skyLight:0x89b7ff,ground:0x293f25,overcast:0x273342,exposure:.75,cloudLight:[.103,.164,.299],cloudShade:[.006,.012,.024]},
};
export function normalizeSolar(value:unknown):SolarPreset{return solarPresets.includes(value as SolarPreset)?value as SolarPreset:'day'}
export function solarDirection(preset:SolarPreset):[number,number,number]{const [east,north,up]=solarProfiles[preset].enu;const norm=Math.hypot(east,north,up);return [east/norm,up/norm,-north/norm]}
