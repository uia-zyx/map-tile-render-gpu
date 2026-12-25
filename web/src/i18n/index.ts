import {useSyncExternalStore} from 'react';
export type Language='ru'|'en';
type Values=Record<string,string|number|null|undefined>;
export type Dictionary=Record<string,string>;
const STORAGE='map-tile-gpu.language';
const listeners=new Set<()=>void>();
const catalogSources=import.meta.glob<Dictionary>('./*.en.ts',{eager:true,import:'default'});
export const english:Dictionary=Object.assign(Object.create(null) as Dictionary,...Object.values(catalogSources));
function detect():Language {
 try { const requested=typeof location!=='undefined'?new URLSearchParams(location.search).get('lang'):null;if(requested==='ru'||requested==='en')return requested;const explicit=localStorage.getItem(STORAGE); if(explicit==='ru'||explicit==='en')return explicit; }catch{}
 return typeof window==='undefined'||typeof navigator==='undefined'||navigator.language.toLowerCase().startsWith('ru')?'ru':'en';
}
let language:Language=detect();
function documentLanguage(){if(typeof document!=='undefined') document.documentElement.lang=language;}
documentLanguage();
export function setLanguage(next:Language){if(next!=='ru'&&next!=='en')return;try{localStorage.setItem(STORAGE,next);if(typeof location!=='undefined'&&new URLSearchParams(location.search).has('lang')){const url=new URL(location.href);url.searchParams.set('lang',next);history.replaceState(history.state,'',url);}}catch{}if(next===language)return;language=next;documentLanguage();listeners.forEach(f=>f());}
export function getLanguage(){return language;}
export function subscribeLanguage(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};}
export function formatTranslation(key:string,values:Values={},lang:Language=language):string {const trimmed=key.trim();const value=lang==='en'?(english[key]??(english[trimmed]?key.replace(trimmed,english[trimmed]):key)):key;return value.replace(/\{([A-Za-z0-9_]+)\}/g,(match,name)=>Object.prototype.hasOwnProperty.call(values,name)?String(values[name]??''):match);}
export function translate(key:string,values?:Values){return formatTranslation(key,values);}
export function useTranslation(){const language=useSyncExternalStore(subscribeLanguage,getLanguage,()=> 'ru' as Language);return{language,t:(key:string,values?:Values)=>formatTranslation(key,values,language),setLanguage};}

const issuePrefixes=["Источники недоступны:","Метаданные таблицы недоступны:","Не удалось изменить дерево:","Не удалось сохранить:","Не удалось загрузить файл · HTTP"];
export function translateIssue(t:(key:string,values?:Values)=>string,message:string):string {const prefix=issuePrefixes.find(p=>message.startsWith(p+" "));return prefix?t(prefix)+" "+t(message.slice(prefix.length+1)):t(message);}
