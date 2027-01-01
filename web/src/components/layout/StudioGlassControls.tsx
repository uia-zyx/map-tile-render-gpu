import {Children,Component,lazy,Suspense,isValidElement,type ReactElement,type ComponentPropsWithRef,type ReactNode,type HTMLAttributes} from 'react';
import {useGlassEnabled} from './StudioGlass';
import type {ToolHelpId} from '../../domain/ui/toolHelp';
/** A decorative library error must never make the existing map/editor unusable. */
class GlassFallbackBoundary extends Component<{fallback:ReactNode;children:ReactNode},{failed:boolean}>{
 state={failed:false};static getDerivedStateFromError(){return {failed:true};}render(){return this.state.failed?this.props.fallback:this.props.children;}
}
function GlassFallback({fallback,children}:{fallback:ReactNode;children:ReactNode}){return <GlassFallbackBoundary fallback={fallback}><Suspense fallback={fallback}>{children}</Suspense></GlassFallbackBoundary>;}
const GlassButton=lazy(()=>import('../../vendor/liquid-glass/glass-button'));
const GlassCard=lazy(()=>import('../../vendor/liquid-glass/glass-card'));
const GlassInput=lazy(()=>import('../../vendor/liquid-glass/glass-input'));
const GlassSelect=lazy(()=>import('../../vendor/liquid-glass/glass-select'));
const GlassCheckbox=lazy(()=>import('../../vendor/liquid-glass/controls/Checkbox'));
const GlassSwitch=lazy(()=>import('../../vendor/liquid-glass/controls/Switch'));
const GlassRange=lazy(()=>import('../../vendor/liquid-glass/controls/RangeSlider'));
const GlassTabs=lazy(()=>import('../../vendor/liquid-glass/glass-tabs').then(m=>({default:m.GlassTabs<string>})));
/** The original kit wraps the existing native button. Its ref, type, disabled,
 * accessible name, handling and test selectors stay unchanged. */
export function StudioButton(props:ComponentPropsWithRef<'button'>){
 const active=useGlassEnabled();const {children,...rest}=props;
 const button=<button {...rest}>{children}</button>;
 if(!active)return button;
 return <GlassFallback fallback={button}><GlassButton asChild size="sm" material="tinted" surface="liquid" pull={false} className="studio-liquid-button">{button}</GlassButton></GlassFallback>;
}
export function StudioCard({children,...props}:HTMLAttributes<HTMLElement>){
 const active=useGlassEnabled(),fallback=<section {...props}>{children}</section>;
 if(!active)return fallback;
 return <GlassFallback fallback={fallback}><GlassCard {...props} material="tinted" surface="frosted" adaptive={false} live={false} className={(props.className??'')+' studio-liquid-card'}>{children}</GlassCard></GlassFallback>;
}
export function StudioSearch({value,onChange,label,icon}:{value:string;onChange:(s:string)=>void;label:string;icon?:ReactNode}){
 const active=useGlassEnabled(),fallback=<div className="search">{icon}<input aria-label={label} placeholder={label} value={value} onChange={e=>onChange(e.target.value)}/></div>;
 if(!active)return fallback;
 return <GlassFallback fallback={fallback}><GlassInput size="sm" material="tinted" surface="liquid" className="studio-liquid-input" start={icon} clearable={false} aria-label={label} placeholder={label} value={value} onValueChange={onChange}/></GlassFallback>;
}
export function StudioSelect({label,value,options,onChange,disabled=false,id,help}:{label:string;value:string;options:{value:string;label:string;disabled?:boolean}[];onChange:(v:string)=>void;disabled?:boolean;id?:string;help?:ToolHelpId}){
 const active=useGlassEnabled(),fallback=<label className="field">{label}<select id={id} aria-label={label} data-tool-help={help} value={value} disabled={disabled} onChange={e=>onChange(e.target.value)}>{options.map(o=><option key={o.value} value={o.value} disabled={o.disabled}>{o.label}</option>)}</select></label>;
 if(!active)return fallback;
 return <div data-tool-help={help} className="studio-liquid-field"><GlassFallback fallback={fallback}><GlassSelect label={label} value={value} options={options} disabled={disabled} className="studio-liquid-select" opaquePopup onValueChange={v=>{if(v!==null)onChange(v);}}/></GlassFallback></div>;
}
export function StudioCheck({label,checked,onChange,disabled=false,help,switchControl=false}:{label:string;checked:boolean;onChange:(b:boolean)=>void;disabled?:boolean;help?:ToolHelpId;switchControl?:boolean}){
 const active=useGlassEnabled(),fallback=<label className="checkbox-row"><input data-tool-help={help} type="checkbox" checked={checked} disabled={disabled} onChange={e=>onChange(e.target.checked)}/> {label}</label>;
 if(!active)return fallback;
 return <div data-tool-help={help} className="studio-liquid-check"><GlassFallback fallback={fallback}>{switchControl?<GlassSwitch size="sm" label={label} checked={checked} disabled={disabled} onChange={onChange}/>:<GlassCheckbox size="sm" label={label} checked={checked} disabled={disabled} onChange={onChange}/>}</GlassFallback></div>;
}
export function StudioRange({label,value,onChange,min,max,step,disabled=false,help}:{label:string;value:number;onChange:(v:number)=>void;min:number;max:number;step:number;disabled?:boolean;help?:ToolHelpId}){
 const active=useGlassEnabled(),fallback=<input aria-label={label} data-tool-help={help} type="range" min={min} max={max} step={step} value={value} disabled={disabled} onChange={e=>onChange(e.target.valueAsNumber)}/>;
 if(!active||disabled)return fallback;
 return <div data-tool-help={help} className="studio-liquid-range"><GlassFallback fallback={fallback}><GlassRange size="sm" label={label} min={min} max={max} step={step} value={value} onChange={onChange} showValue={false} lensScale={.6}/></GlassFallback></div>;
}
export function StudioTabs<T extends string>({label,value,options,onChange}:{label:string;value:T;options:{value:T;label:ReactNode}[];onChange:(v:T)=>void}){
 const active=useGlassEnabled(),fallback=<div role="group" aria-label={label} className="studio-liquid-tabs-fallback">{options.map(o=><button key={o.value} type="button" aria-pressed={o.value===value} onClick={()=>onChange(o.value)}>{o.label}</button>)}</div>;
 if(!active)return fallback;
 return <GlassFallback fallback={fallback}><GlassTabs aria-label={label} value={value} options={options} onValueChange={v=>onChange(v as T)} size="sm" surface="frosted" className="studio-liquid-tabs"/></GlassFallback>;
}

const LibraryToolbar=lazy(()=>import('../../vendor/liquid-glass/glass-button-group').then(m=>({default:({children,label,vertical,className}:{children:ReactNode;label:string;vertical:boolean;className:string})=><m.GlassButtonGroup material="tinted" surface="liquid" orientation={vertical?'vertical':'horizontal'} aria-label={label} size="sm" className={className+' studio-liquid-group'}>{Children.map(children,child=>isValidElement(child)?<m.GlassButtonGroupItem asChild>{child as ReactElement}</m.GlassButtonGroupItem>:child)}</m.GlassButtonGroup>})));
export function StudioToolbarGroup({children,label,vertical=false,className=''}:{children:ReactNode;label:string;vertical?:boolean;className?:string}){
 const active=useGlassEnabled(),fallback=<div className={className} role="group" aria-label={label}>{children}</div>;
 return active?<GlassFallback fallback={fallback}><LibraryToolbar children={children} label={label} vertical={vertical} className={className}/></GlassFallback>:fallback;
}
export function StudioMenuSurface(props:ComponentPropsWithRef<'div'>){
 const active=useGlassEnabled();const {children,...rest}=props;const fallback=<div {...rest}>{children}</div>;
 return active?<GlassFallback fallback={fallback}><GlassCard {...rest} className={(rest.className??'')+' studio-liquid-menu'} material="tinted" surface="frosted" adaptive={false} live={false}>{children}</GlassCard></GlassFallback>:fallback;
}
const LibraryActionMenu=lazy(()=>import('../../vendor/liquid-glass/glass-dropdown-menu').then(m=>({default:({label,icon,items}:{label:string;icon?:ReactNode;items:{label:string;action:()=>void;icon?:ReactNode}[]})=><m.GlassDropdownMenu surface="frosted"><m.GlassDropdownMenuTrigger className="studio-liquid-action-trigger">{icon}{label}</m.GlassDropdownMenuTrigger><m.GlassDropdownMenuContent align="start" className="studio-liquid-action-menu">{items.map(item=><m.GlassDropdownMenuItem key={item.label} onSelect={item.action}>{item.icon}{item.label}</m.GlassDropdownMenuItem>)}</m.GlassDropdownMenuContent></m.GlassDropdownMenu>})));
export function StudioActionMenu({label,icon,items}:{label:string;icon?:ReactNode;items:{label:string;action:()=>void;icon?:ReactNode}[]}){
 const active=useGlassEnabled(),fallback=<details className="data-advanced"><summary>{icon} {label}</summary>{items.map(item=><button key={item.label} className="secondary wide" onClick={item.action}>{item.icon} {item.label}</button>)}</details>;
 return active?<GlassFallback fallback={fallback}><LibraryActionMenu label={label} icon={icon} items={items}/></GlassFallback>:fallback;
}
const LibraryPopover=lazy(()=>import('../../vendor/liquid-glass/glass-popover').then(m=>({default:({label,children,help}:{label:string;children:ReactNode;help?:ToolHelpId})=><m.GlassPopover surface="frosted"><m.GlassPopoverTrigger data-tool-help={help} className="studio-liquid-preview-trigger">{label}</m.GlassPopoverTrigger><m.GlassPopoverContent align="center" className="studio-liquid-preview-popover"><m.GlassPopoverTitle>{label}</m.GlassPopoverTitle>{children}</m.GlassPopoverContent></m.GlassPopover>})));
export function StudioPopover({label,children,help}:{label:string;children:ReactNode;help?:ToolHelpId}){
 const active=useGlassEnabled(),fallback=<details className="composition-help"><summary data-tool-help={help}>{label}</summary>{children}</details>;
 return active?<GlassFallback fallback={fallback}><LibraryPopover label={label} children={children} help={help}/></GlassFallback>:fallback;
}


