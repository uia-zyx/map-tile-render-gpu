/// <reference types="vite/client" />
import {describe,it,expect} from 'vitest';
import ts from 'typescript';
import {english,formatTranslation,getLanguage,setLanguage,subscribeLanguage} from './index';
const components=import.meta.glob<string>(['../app/App.tsx','../components/**/*.tsx'],{eager:true,query:'?raw',import:'default'});
const catalogs=import.meta.glob<Record<string,string>>('./*.en.ts',{eager:true,import:'default'});
const tokens=(s:string)=>Array.from(s.matchAll(/\{([A-Za-z0-9_]+)\}/g),m=>m[1]).sort();
describe('Studio localization',()=>{
 it('contains every literal translation call and no hard-coded Cyrillic JSX/attribute labels',()=>{
  const missing:string[]=[];
  for(const [file,source] of Object.entries(components)){
   const ast=ts.createSourceFile(file,source,ts.ScriptTarget.Latest,true,ts.ScriptKind.TSX);
   const visit=(node:ts.Node)=>{
    if(ts.isCallExpression(node)&&['t','tr'].includes(node.expression.getText(ast))&&node.arguments[0]&&ts.isStringLiteral(node.arguments[0])){
     const key=node.arguments[0].text;if(/[\u0400-\u04ff]/.test(key)&&!(key in english)&&!(key.trim() in english))missing.push(file+': '+key);
    }
    if(ts.isJsxText(node)&&/[\u0400-\u04ff]/.test(node.text))missing.push(file+': untranslated JSX '+node.text.trim());
    if(ts.isJsxAttribute(node)&&node.initializer&&ts.isStringLiteral(node.initializer)&&/[\u0400-\u04ff]/.test(node.initializer.text))missing.push(file+': untranslated attribute '+node.initializer.text);
    ts.forEachChild(node,visit);
   };visit(ast);
  }
  expect(missing).toEqual([]);
  expect(Object.keys(english).length).toBeGreaterThan(1500);
 },20000);
 it('keeps placeholder names identical in each English message and shared catalog keys consistent',()=>{
  const seen=new Map<string,string>(),errors:string[]=[];
  for(const [file,catalog] of Object.entries(catalogs))for(const [key,value] of Object.entries(catalog)){
   if(JSON.stringify(tokens(key))!==JSON.stringify(tokens(value)))errors.push(file+': placeholder '+key);
   if(seen.has(key)&&seen.get(key)!==value)errors.push(file+': conflict '+key);
   seen.set(key,value);
  }
  expect(errors).toEqual([]);
 });
 it('keeps universal symbol, style and layer action labels neutral',()=>{
  const generic=['../components/styles/StyleEditor.tsx','../components/styles/PatternOptions.tsx','../components/styles/BuildingAggregationOptions.tsx','../components/styles/GeneralizationOptions.tsx','../components/data/ProjectPicker.tsx','../components/export/SheetPanel.tsx'];
  for(const file of generic){
   const source=components[file];expect(source).toBeTruthy();
   expect(source,`${file}: theme-specific generic label`).not.toMatch(/Автоматические гражданские|Гражданские условные знаки|Чёрные топографические|гражданских символов|Гидрография первой \(гражданский\)|полигонов \(только здания\)/i);
  }
  expect(english['Автоматический символ по классу']).toBe('Automatic symbol by feature class');
  expect(english['Монохромные символы']).toBe('Monochrome symbols');
  expect(english['Библиотека символов']).toBe('Symbol library');
  expect(english['Общий контур полигонов']).toBe('Common polygon outline');
  expect(english['Только объекты с признаком здания.']).toBe('Only features tagged as buildings.');
  for(const file of ['../components/styles/BuildingAggregationOptions.tsx','../components/styles/GeneralizationOptions.tsx'])expect(components[file]).toContain('Только объекты с признаком здания.');
 });
 it('switches subscribers without changing data and interpolates user titles verbatim',()=>{
  const initial=getLanguage(),changes:string[]=[];const off=subscribeLanguage(()=>changes.push(getLanguage()));
  try{setLanguage('en');expect(formatTranslation('Данные')).toBe('Data');
   expect(formatTranslation('Удалить {kind} «{title}»{count}? Источники и файлы останутся.',{kind:'layer',title:'Реки {name}',count:''})).toContain('Реки {name}');
   expect(formatTranslation('произвольное имя пользователя')).toBe('произвольное имя пользователя');expect(formatTranslation('__proto__')).toBe('__proto__');expect(formatTranslation('constructor')).toBe('constructor');
   setLanguage('ru');expect(formatTranslation('Данные')).toBe('Данные');expect(changes.at(-1)).toBe('ru');
  }finally{off();setLanguage(initial);}
 });
});
