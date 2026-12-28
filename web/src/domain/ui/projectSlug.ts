const transliteration:Record<string,string>={а:'a',б:'b',в:'v',г:'g',д:'d',е:'e',ё:'yo',ж:'zh',з:'z',и:'i',й:'y',к:'k',л:'l',м:'m',н:'n',о:'o',п:'p',р:'r',с:'s',т:'t',у:'u',ф:'f',х:'kh',ц:'ts',ч:'ch',ш:'sh',щ:'sch',ъ:'',ы:'y',ь:'',э:'e',ю:'yu',я:'ya'};
export function projectSlug(title:string,existing:Iterable<string>):string{
 if(!title.trim())return '';
 const used=new Set([...existing,'status']);
 const base=Array.from(title.toLowerCase(),char=>transliteration[char]??char).join('').normalize('NFD').replace(/[\u0300-\u036f]/g,'').replace(/[^a-z0-9]+/g,'-').replace(/^-+|-+$/g,'').slice(0,70).replace(/-+$/,'')||'map';
 let next=base;
 for(let i=2;used.has(next);i++)next=base+'-'+i;
 return next;
}
export function availableProjectSlug(id:string,existing:Iterable<string>){return /^[A-Za-z0-9_-]{1,80}$/.test(id)&&id!=='status'&&![...existing].includes(id);}
