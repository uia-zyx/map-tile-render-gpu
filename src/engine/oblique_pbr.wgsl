// PBR tile shader. Optical aerial material profiles use a nonrepeating
// world-space integer lattice plus a camera-local floating-point chart.
struct Globals {
    light: vec4<f32>,
    view_dir: vec4<f32>,
    ambient: vec4<f32>,
    settings: vec4<f32>, // night, projected m/px, _, _
    world_cells: vec4<i32>, // global 1024m chart origin, x/y
    shadow_pos: vec4<f32>, // local light-plane origin, inverse extent, texel metres
    shadow_depth: vec4<f32>, // minimum z, inverse z range, inverse size, enabled
    imagery_rect: vec4<f32>, // local west/north, reciprocal width/height
    imagery_settings: vec4<f32>, // opacity, multiply, enabled, reserved
    solar_color: vec4<f32>, // linear RGB and profile override flag
};
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var diffuse_maps: texture_2d_array<f32>;
@group(0) @binding(2) var normal_rough_maps: texture_2d_array<f32>;
@group(0) @binding(3) var material_sampler: sampler;
@group(0) @binding(4) var sun_depth: texture_depth_2d;
@group(0) @binding(5) var sun_sampler: sampler_comparison;
@group(0) @binding(6) var imagery_map: texture_2d<f32>;
@group(0) @binding(7) var imagery_sampler: sampler;
@group(0) @binding(8) var height_ao_maps: texture_2d_array<f32>;
@group(0) @binding(9) var foliage_map: texture_2d<f32>;
@group(0) @binding(10) var foliage_sampler: sampler;
const LEAF_ALPHA_CUTOFF:f32=0.45;
fn light_coord(pos:vec3<f32>)->vec3<f32>{
    let q=pos.xy-g.light.xy/g.light.z*pos.z;
    return vec3((q-g.shadow_pos.xy)*g.shadow_pos.z,(pos.z-g.shadow_depth.x)*g.shadow_depth.y);
}
struct LightOut{@builtin(position) clip:vec4<f32>,@location(0) uv:vec2<f32>,@location(1) @interpolate(flat) leaf:f32}
@vertex fn light_vertex(@location(0) pos:vec3<f32>,@location(1) uv:vec2<f32>,@location(2) leaf:f32)->LightOut{
    let q=light_coord(pos);
    return LightOut(vec4(q.xy*2.0-1.0,q.z,1.0),uv,leaf);
}
@fragment fn light_fragment(v:LightOut){
    let gx=dpdx(v.uv);let gy=dpdy(v.uv);
    if v.leaf>0.5{
        let cutout=textureSampleGrad(foliage_map,foliage_sampler,v.uv,gx,gy);
        if cutout.a<LEAF_ALPHA_CUTOFF{discard;}
    }
}
// Compare actual occluder depth along directional sun rays. Four bounded
// nearest comparison samples soften texel edges; bias follows face slope,
// not material bump normals. No full-screen blur or artificial dark overlay.
fn terrain_visibility(pos:vec3<f32>,face:vec3<f32>)->f32{
    if g.shadow_depth.w<0.5{return 1.0;}
    let q=light_coord(pos);let uv=vec2(q.x,1.0-q.y);let px=g.shadow_depth.z;
    if any(uv<vec2(px*1.5))||any(uv>vec2(1.0-px*1.5)){return 1.0;}
    let l=normalize(g.light.xyz);
    let incidence=max(abs(dot(normalize(face),l)),0.2);
    let bias=max(0.35,g.shadow_pos.w*(0.6+0.6*(1.0-incidence)/incidence))*g.shadow_depth.y;
    let reference=q.z+bias;
    let d=px*0.5;
    return 0.25*(textureSampleCompareLevel(sun_depth,sun_sampler,uv+vec2(-d,-d),reference)+
        textureSampleCompareLevel(sun_depth,sun_sampler,uv+vec2(d,-d),reference)+
        textureSampleCompareLevel(sun_depth,sun_sampler,uv+vec2(-d,d),reference)+
        textureSampleCompareLevel(sun_depth,sun_sampler,uv+vec2(d,d),reference));
}
struct Vertex {
    @location(0) clip: vec3<f32>,
    @location(1) pos: vec3<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) color: vec3<f32>,
    @location(4) pbr: vec4<f32>, // roughness, metallic, AO, bump amplitude
    @location(5) emission_kind: vec4<f32>, // RGB emission, profile
    @location(6) depth_plane: vec4<f32>,
    @location(7) imagery: f32,
    @location(8) material_uv: vec2<f32>,
    @location(9) material_surface: vec4<f32>,
    @location(10) leaf_uv: vec2<f32>,
    @location(11) leaf: f32,
};
struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) pos: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) color: vec3<f32>,
    @location(3) @interpolate(flat) pbr: vec4<f32>,
    @location(4) @interpolate(flat) emission_kind: vec4<f32>,
    @location(5) @interpolate(flat) depth_plane: vec4<f32>,
    @location(6) @interpolate(flat) imagery: f32,
    @location(7) material_uv: vec2<f32>,
    @location(8) @interpolate(flat) material_surface: vec4<f32>,
    @location(9) leaf_uv: vec2<f32>,
    @location(10) @interpolate(flat) leaf: f32,
};
@vertex fn vertex(v: Vertex) -> Out {
    return Out(vec4(v.clip, 1.0), v.pos, v.normal, v.color, v.pbr, v.emission_kind, v.depth_plane, v.imagery,v.material_uv,v.material_surface,v.leaf_uv,v.leaf);
}
const PI:f32 = 3.14159265359;
// World-space hash of full signed lattice coordinates, not modulo a
// short repeating texture. Local chart coordinates keep subpixel detail at
// far-away Web Mercator positions. Integer offsets preserve neighboring tiles.
fn lattice(p:vec2<i32>)->f32{
    let cell=bitcast<vec2<u32>>(p);
    var h=cell.x*1664525u+cell.y*1013904223u+374761393u;
    h=(h^(h>>13u))*1274126177u;
    h=h^(h>>16u);
    return f32(h&65535u)/32767.5-1.0;
}
fn surface_noise(pos:vec2<f32>,count:i32,chart:vec2<i32>,footprint:f32)->vec3<f32>{
    let freq=f32(count)/1024.0;
    if freq*footprint>=0.5{return vec3(0.0);}
    let q=pos*freq;
    let cell=vec2<i32>(floor(q))+chart*count;
    let f=fract(q);
    let u=f*f*(3.0-2.0*f);
    let du=6.0*f*(1.0-f)*freq;
    let a=lattice(cell);let b=lattice(cell+vec2(1,0));
    let c=lattice(cell+vec2(0,1));let d=lattice(cell+vec2(1,1));
    let ab=mix(a,b,u.x);let cd=mix(c,d,u.x);
    let attenuation=1.0-smoothstep(0.12,0.5,freq*footprint);
    return vec3(mix(ab,cd,u.y),mix(b-a,d-c,u.y)*du.x,(cd-ab)*du.y)*attenuation;
}
fn terrain_noise(pos:vec3<f32>,count:i32,footprint:f32)->vec4<f32>{
    let n=surface_noise(pos.xy,count,g.world_cells.xy,footprint);return vec4(n,0.0);
}
// Whole-canopy reflectance: same fixed metric lattice, interpolation,
// scale weights and attenuation as scene_assets::canopy_reflectance. The
// 1024-m integer chart preserves phase for negative coordinates and far
// Web Mercator positions, including octave scales larger than a chart.
const CANOPY_SCALES:array<i32,8>=array<i32,8>(8,32,128,512,2048,8192,32768,131072);
fn canopy_octave(pos:vec2<f32>,step:i32,i:i32)->vec3<f32>{
    let chart=g.world_cells.xy;
    var base:vec2<i32>;
    var q:vec2<f32>;
    if step<=1024{base=chart*(1024/step);q=pos/f32(step);}
    else{let d=step/1024;let rem=((chart%vec2(d))+vec2(d))%vec2(d);base=(chart-rem)/vec2(d);q=(pos+vec2<f32>(rem)*1024.0)/f32(step);}
    q+=fract(vec2(f32(i)*0.371,f32(i)*0.613));
    let cell=base+vec2<i32>(floor(q))+vec2(i*7919,i*104729);
    let f=fract(q);let u=f*f*(3.0-2.0*f);let du=6.0*f*(1.0-f);
    let a=lattice(cell);let b=lattice(cell+vec2(1,0));let c=lattice(cell+vec2(0,1));let d=lattice(cell+vec2(1,1));
    let ab=mix(a,b,u.x);let cd=mix(c,d,u.x);
    return vec3(mix(ab,cd,u.y),mix(b-a,d-c,u.y)*du.x,(cd-ab)*du.y);
}
fn canopy_reflectance(pos:vec2<f32>,footprint:f32)->vec3<f32>{
    let m=max(footprint,0.05);let strength=0.36+0.64*smoothstep(0.35,2.4,m);
    var n=0.0;var grad=0.0;var sum=0.0;
    for(var i=0u;i<8u;i+=1u){
        let step=CANOPY_SCALES[i];let attenuation=1.0-smoothstep(0.15,0.5,m/f32(step));if attenuation<=0.0{continue;}
        let age=log2(f32(step)/(m*4.0));let weight=attenuation/(1.0+0.7*age*age);
        let v=canopy_octave(pos,step,i32(i));n+=v.x*weight;grad+=(v.y*0.55-v.z*0.45)*weight;sum+=weight;
    }
    if sum<=0.0{return vec3(1.0);}
    n/=sum;grad=clamp(grad/sum,-1.0,1.0);
    let lighting=clamp(0.76+0.50*smoothstep(-0.45,0.45,n)+0.13*grad,0.58,1.42);
    let channels=lighting*vec3(0.96+0.10*n,1.025-0.04*n,0.93+0.08*n);
    return mix(vec3(1.0),channels,strength);
}
// Mapped ground reflectance profiles share the native CPU metric lattice.
// The source polygons remain exact; no observed vegetation or terrain is implied.
fn ground_reflectance(profile:i32,pos:vec2<f32>,footprint:f32)->vec3<f32>{
    if profile==1{return canopy_reflectance(pos,footprint);}
    let m=max(footprint,0.05);var n=0.0;var grad=0.0;var sum=0.0;
    for(var i=0u;i<8u;i+=1u){
        let step=CANOPY_SCALES[i];let attenuation=1.0-smoothstep(0.15,0.5,m/f32(step));if attenuation<=0.0{continue;}
        let age=log2(f32(step)/(m*4.0));let weight=attenuation/(1.0+0.7*age*age);
        let v=canopy_octave(pos,step,i32(i)+profile*11);n+=v.x*weight;grad+=(v.y*0.55-v.z*0.45)*weight;sum+=weight;
    }
    if sum<=0.0{return vec3(1.0);}
    n/=sum;grad=clamp(grad/sum,-1.0,1.0);
    // Keep in sync with native Cropland ground_reflectance. Modulation
    // of source colour only, not inferred crop identity or row location.
    if profile==6{
        let light=0.96+0.23*n+0.035*grad;
        return clamp(light*vec3(0.94+0.07*n,1.05+0.04*n,0.80+0.09*n),vec3(0.65),vec3(1.35));
    }
    if profile==7{
        let light=0.76+0.40*smoothstep(-0.65,0.55,n)+0.08*grad;
        return clamp(light*vec3(1.02+0.10*n,0.90+0.06*n,0.77+0.09*n),vec3(0.45),vec3(1.35));
    }
    if profile==8{
        let light=0.69+0.30*smoothstep(-0.55,0.55,n)+0.06*grad;
        return clamp(light*vec3(0.88,1.03,0.84),vec3(0.45),vec3(1.35));
    }
    var lighting=1.0;var chroma=vec3(0.0);
    switch profile{
        case 2:{lighting=1.0+0.21*n+0.045*grad;chroma=vec3(0.055,-0.018,0.04);}
        case 3:{lighting=0.91+0.27*smoothstep(-0.45,0.45,n)+0.085*grad;chroma=vec3(0.065,-0.024,0.06);}
        case 4:{lighting=1.0+0.12*n+0.025*grad;chroma=vec3(0.028,0.008,-0.035);}
        case 5:{lighting=1.0+0.30*n+0.065*grad;chroma=vec3(0.018,0.0,-0.025);}
        case 9:{lighting=0.95+0.25*n+0.045*grad;chroma=vec3(0.035,0.015,-0.025);}
        case 10:{lighting=0.91+0.24*n+0.04*grad;chroma=vec3(0.025,0.0,-0.025);}
        default:{return vec3(1.0);}
    }
    return clamp(lighting*(vec3(1.0)+chroma*n),vec3(0.65),vec3(1.35));
}
fn muted(c:vec3<f32>,amount:f32)->vec3<f32>{
    return mix(c,vec3(dot(c,vec3(0.2126,0.7152,0.0722))),amount);
}
// 256px photoscanned CC0 textures sampled at a documented repeat scale.
// A second rotated sample blended by a nonrepeating global noise field
// suppresses patch repetition; explicit trilinear LOD follows tile GSD.
struct PhotoDetail {
    albedo:vec3<f32>,
    tangent_normal:vec3<f32>,
    roughness:f32,
    ao:f32,
    weight:f32,
};
fn tangent_frame(n:vec3<f32>,dx:vec3<f32>,dy:vec3<f32>,gx:vec2<f32>,gy:vec2<f32>)->mat3x3<f32>{
    let determinant=gx.x*gy.y-gx.y*gy.x;
    var tangent=dx*gy.y-dy*gx.y;
    var bitangent=dy*gx.x-dx*gy.x;
    if determinant<0.0{tangent=-tangent;bitangent=-bitangent;}
    tangent-=n*dot(n,tangent);
    if dot(tangent,tangent)<1e-14{tangent=cross(select(vec3(0.0,0.0,1.0),vec3(0.0,1.0,0.0),abs(n.z)>0.9),n);}
    let t=normalize(tangent);
    bitangent-=n*dot(n,bitangent)+t*dot(t,bitangent);
    if dot(bitangent,bitangent)<1e-14{bitangent=cross(n,t);}
    return mat3x3(t,normalize(bitangent),n);
}
// Source height is used only as a tiny close-view UV offset. No vertex or
// shadow displacement, no POM raymarch, no unsupported high-angle relief.
fn photo_detail(pos:vec3<f32>,layer:i32,repeat_m:f32,mean:vec3<f32>,uv0:vec2<f32>,gx:vec2<f32>,gy:vec2<f32>,footprint:f32,relief_m:f32,view_tangent:vec3<f32>)->PhotoDetail{
    let lod=clamp(log2(max(1.0,footprint*256.0/repeat_m)),0.0,8.0);
    let weight=1.0-smoothstep(5.5,8.0,lod);
    if weight<=0.0{return PhotoDetail(vec3(1.0),vec3(0.0,0.0,1.0),0.7,1.0,0.0);}
    var uv=uv0;
    let relief=1.0-smoothstep(0.045,0.18,footprint);
    if relief>0.0&&relief_m>0.0&&view_tangent.z>0.20{
        let height=textureSampleGrad(height_ao_maps,material_sampler,uv,layer,gx,gy).r;
        let offset=view_tangent.xy/max(view_tangent.z,0.30)*(height-0.5)*(relief_m/repeat_m)*relief;
        uv-=clamp(offset,vec2(-0.025),vec2(0.025));
    }
    let other=vec2(-uv.y,uv.x)+vec2(0.29,0.71);
    let blend=0.20+0.60*smoothstep(-0.45,0.45,terrain_noise(pos,16,footprint).x);
    let rx=vec2(-gx.y,gx.x);let ry=vec2(-gy.y,gy.x);
    let a=textureSampleGrad(diffuse_maps,material_sampler,uv,layer,gx,gy).rgb;
    let b=textureSampleGrad(diffuse_maps,material_sampler,other,layer,rx,ry).rgb;
    let c=textureSampleGrad(normal_rough_maps,material_sampler,uv,layer,gx,gy);
    let d=textureSampleGrad(normal_rough_maps,material_sampler,other,layer,rx,ry);
    let cavity=textureSampleGrad(height_ao_maps,material_sampler,uv,layer,gx,gy).g;
    let cavity2=textureSampleGrad(height_ao_maps,material_sampler,other,layer,rx,ry).g;
    let na=c.xyz*2.0-1.0;let nb=d.xyz*2.0-1.0;
    let rotated=vec3(nb.y,-nb.x,nb.z);
    return PhotoDetail(clamp(mix(a,b,blend)/mean,vec3(0.45),vec3(1.75)),normalize(mix(na,rotated,blend)),mix(c.w,d.w,blend),mix(cavity,cavity2,blend),weight);
}
fn fresnel(cos_theta:f32, f0:vec3<f32>) -> vec3<f32> {
    let x=1.0-cos_theta;let x2=x*x;return f0+(vec3(1.0)-f0)*x2*x2*x;
}
fn ggx(nh:f32, r:f32) -> f32 {
    let a=r*r; let a2=a*a;
    let d=nh*nh*(a2-1.0)+1.0;
    return a2/max(PI*d*d,0.00005);
}
fn smith(nv:f32, nl:f32, r:f32)->f32{
    let k=(r+1.0)*(r+1.0)/8.0;
    return nv/(nv*(1.0-k)+k)*nl/(nl*(1.0-k)+k);
}
// Georeferenced raster is valid only on tagged ground/DEM faces. Texture
// filtering uses linear premultiplied channels and explicit surface gradients.
// The result is a material albedo before lighting, never a screen overlay.
fn imagery_albedo(base:vec3<f32>,v:Out,dx:vec3<f32>,dy:vec3<f32>)->vec3<f32>{
    if v.imagery<0.5||g.imagery_settings.z<0.5{return base;}
    let rect=g.imagery_rect;
    let uv=vec2((v.pos.x-rect.x)*rect.z,(rect.y-v.pos.y)*rect.w);
    if any(uv<vec2(0.0))||any(uv>vec2(1.0)){return base;}
    let scale=vec2(rect.z,-rect.w);
    let texel=textureSampleGrad(imagery_map,imagery_sampler,uv,dx.xy*scale,dy.xy*scale);
    if texel.a<0.00001{return base;}
    let src=clamp(texel.rgb/texel.a,vec3(0.0),vec3(1.0));
    let mixed=select(src,base*src,g.imagery_settings.y>0.5);
    return mix(base,mixed,texel.a*g.imagery_settings.x);
}
fn shade(v:Out)->vec4<f32>{
    // Compute derivatives in uniform fragment flow, before material branches.
    // True projected surface footprints suppress oblique/high-frequency alias.
    let world_dx=dpdx(v.pos);let world_dy=dpdy(v.pos);
    let building_dx=dpdx(v.material_uv);let building_dy=dpdy(v.material_uv);
    let leaf_dx=dpdx(v.leaf_uv);let leaf_dy=dpdy(v.leaf_uv);
    let footprint=max(g.settings.y,max(length(world_dx.xy),length(world_dy.xy)));
    let footprint_xz=max(g.settings.y,max(length(world_dx.xz),length(world_dy.xz)));
    let footprint_yz=max(g.settings.y,max(length(world_dx.yz),length(world_dy.yz)));
    let kind=u32(v.emission_kind.w+0.5);
    let night=g.settings.x;
    var base=v.color;
    if v.material_surface.w< -0.5 {base*=pow(ground_reflectance(i32(round(-v.material_surface.w)),v.pos.xy,footprint),vec3(2.2));}
    var n=normalize(v.normal);
    // Foliage cutout is a visibility mask, even when material photo maps
    // are disabled for benchmarking. Two-sided leaf cards face the camera
    // for PBR; their physical directional depth still uses real silhouette.
    if v.leaf>0.5{
        let cutout=textureSampleGrad(foliage_map,foliage_sampler,v.leaf_uv,leaf_dx,leaf_dy);
        if cutout.a<LEAF_ALPHA_CUTOFF{discard;}
        if g.settings.z>0.5{base*=clamp(cutout.rgb/max(cutout.a,0.001),vec3(0.0),vec3(1.0));}
        if dot(n,g.view_dir.xyz)<0.0{n=-n;}
    }
    var rough=clamp(v.pbr.x,0.08,1.0);
    var metallic=clamp(v.pbr.y,0.0,1.0);
    var ao=clamp(v.pbr.z,0.0,1.0);
    var micro=vec4(0.0);
    // Physically plausible *illustrative* optical colours: water is dark
    // except at the actual view/light glint angle; canopy and soil variation
    // comes from multiple non-tiled scales, not game-like sine stripes.
    if kind==1u {
        let turbidity=terrain_noise(v.pos,8,footprint);
        micro=terrain_noise(v.pos,128,footprint)*0.07+terrain_noise(v.pos,32,footprint)*0.025;
        base=mix(muted(base,0.22)*0.28,vec3(0.010,0.023,0.030),0.28);
        base*=0.91+turbidity.x*0.13;
        rough=clamp(rough+turbidity.x*0.055,0.12,1.0);
    } else if kind==2u {
        let cluster=terrain_noise(v.pos,64,footprint);
        let broad=terrain_noise(v.pos,8,footprint);
        micro=cluster*0.42+terrain_noise(v.pos,256,footprint)*0.38+terrain_noise(v.pos,32,footprint)*0.20;
        // A steep foliage surface is darker than a grass field. Irregular
        // small patches become darker/brighter leaf clusters near the surface.
        let canopy=1.0-smoothstep(0.35,0.9,n.z);
        base=muted(base,0.18)*mix(vec3(0.65,0.78,0.61),vec3(0.46,0.57,0.44),canopy);
        base*=0.96+0.29*cluster.x+0.22*broad.x+0.14*micro.x;
        rough=clamp(rough+micro.x*0.04,0.08,1.0);
    } else if kind==3u {
        let broad=terrain_noise(v.pos,8,footprint);
        micro=terrain_noise(v.pos,32,footprint)*0.42+terrain_noise(v.pos,128,footprint)*0.32+terrain_noise(v.pos,512,footprint)*0.18;
        base=muted(base,0.28)*vec3(0.87,0.83,0.77);
        base*=0.96+broad.x*0.22+micro.x*0.21;
    } else if kind==4u {
        let up=abs(n.z);
        let roof=terrain_noise(v.pos,64,footprint);
        let xz=surface_noise(v.pos.xz,128,g.world_cells.xz,footprint_xz);
        let yz=surface_noise(v.pos.yz,128,g.world_cells.yz,footprint_yz);
        let side=mix(vec4(xz.x,xz.y,0.0,xz.z),vec4(yz.x,0.0,yz.y,yz.z),abs(n.x));
        micro=mix(side,roof,up)*0.28+terrain_noise(v.pos,256,footprint)*0.17;
        let ageing=terrain_noise(v.pos,16,footprint);
        base=muted(base,0.25)*vec3(0.95,0.93,0.91);
        base*=0.99+micro.x*0.17+ageing.x*0.10;
    } else if kind==5u {
        micro=terrain_noise(v.pos,128,footprint)*0.32+terrain_noise(v.pos,32,footprint)*0.15;
        base=muted(base,0.65)*vec3(0.69,0.72,0.74);
        base*=0.98+micro.x*0.13;
    } else if kind==6u || kind==7u {
        let unlit=imagery_albedo(base,v,world_dx,world_dy)*mix(vec3(1.0),vec3(0.16,0.23,0.39),night);
        // 7 is an internal night-only semantic emitter on saved Unlit paint.
        if kind==7u {let e=unlit+v.emission_kind.xyz;return vec4(clamp(e/(vec3(1.0)+e*0.22),vec3(0.0),vec3(1.0)),1.0);}
        return vec4(unlit,1.0);
    }
    let grad=micro.yzw-n*dot(micro.yzw,n);
    n=normalize(n-grad*v.pbr.w);
    // Actual source maps on the intended physical surfaces. Profile IDs
    // are explicit building metadata, not inferred from paint color.
    let profile=u32(v.material_surface.x+0.5);
    let semantic=v.material_surface.w>0.5&&kind==4u;
    var layer=-1;var repeat_m=4.0;var mean=vec3(1.0);var relief_m=0.0;
    var uv=v.pos.xy/repeat_m;var gx=world_dx.xy/repeat_m;var gy=world_dy.xy/repeat_m;
    var tex_footprint=footprint;var strength=1.0;
    if kind==2u&&n.z>0.65{layer=0;repeat_m=16.0;relief_m=0.035;mean=vec3(0.169675,0.121652,0.025995);}
    if kind==3u&&n.z>0.65{layer=1;repeat_m=8.0;relief_m=0.08;mean=vec3(0.147853,0.104576,0.059753);}
    if kind==5u&&n.z>0.65{layer=3;repeat_m=4.0;relief_m=0.008;mean=vec3(0.136191,0.122689,0.138122);}
    if kind==4u {
        if n.z>0.65{layer=2;repeat_m=4.0;relief_m=0.025;mean=vec3(0.433306,0.277922,0.159368);}
        else{layer=4;repeat_m=4.0;relief_m=0.012;mean=vec3(0.139068,0.117233,0.095116);}
    }
    if semantic {
        repeat_m=max(v.material_surface.y,0.1);strength=clamp(v.material_surface.z,0.0,1.0);
        // Tiles, bitumen and vegetation have compatible photo maps.
        // Stone/brick/stucco use broad concrete relief as a documented
        // illustrative proxy, not a measured facade/material identification.
        if profile==1u{layer=2;relief_m=0.025;mean=vec3(0.433306,0.277922,0.159368);}
        if profile==5u{layer=3;relief_m=0.008;mean=vec3(0.136191,0.122689,0.138122);rough=max(rough,0.85);}
        if profile==7u{layer=0;relief_m=0.035;mean=vec3(0.169675,0.121652,0.025995);rough=max(rough,0.85);}
        if profile==4u||profile==6u||profile==8u||profile==9u{layer=4;relief_m=0.012;mean=vec3(0.139068,0.117233,0.095116);}
        // Non-photographic metal, copper, opaque glazing and wood.
        // Retain user roughness as a relative scale while giving physically
        // distinct surface lobes. This is not transparent glass rendering.
        if profile==2u||profile==3u{layer=-1;metallic=max(metallic,0.75);rough=clamp(rough*0.52,0.12,1.0);}
        if profile==11u{layer=-1;rough=clamp(rough*0.28,0.09,0.5);metallic=max(metallic,0.10);}
        if profile==10u{layer=-1;rough=clamp(rough*1.07,0.25,1.0);}
        uv=v.material_uv;gx=building_dx;gy=building_dy;
        tex_footprint=max(0.0001,max(length(gx),length(gy))*repeat_m);
    }else{
        uv=v.pos.xy/repeat_m;gx=world_dx.xy/repeat_m;gy=world_dy.xy/repeat_m;
        if kind==4u&&n.z<=0.65{
            // Stable YZ/XZ planar facade projection, anchored in the same
            // globally repeating integer chart as the horizontal maps.
            if abs(n.x)>=abs(n.y){uv=v.pos.yz/repeat_m;gx=world_dx.yz/repeat_m;gy=world_dy.yz/repeat_m;tex_footprint=footprint_yz;}
            else{uv=v.pos.xz/repeat_m;gx=world_dx.xz/repeat_m;gy=world_dy.xz/repeat_m;tex_footprint=footprint_xz;}
        }
    }
    if g.settings.z>0.5&&layer>=0&&strength>0.0&&v.leaf<0.5 {
        let frame=tangent_frame(n,world_dx,world_dy,gx,gy);
        let view=normalize(g.view_dir.xyz);
        // Source imagery albedo supersedes synthetic diffuse where valid;
        // suppress excessive synthetic relief over measured orthophoto.
        let imagery_fade=1.0-0.65*clamp(v.imagery*g.imagery_settings.x,0.0,1.0);
        let photo=photo_detail(v.pos,layer,repeat_m,mean,uv,gx,gy,tex_footprint,relief_m*imagery_fade,transpose(frame)*view);
        let weight=photo.weight*strength;
        base*=mix(vec3(1.0),photo.albedo,weight*0.42);
        rough=clamp(mix(rough,photo.roughness,weight*0.45),0.08,1.0);
        ao*=mix(1.0,photo.ao,weight*0.58);
        let detail_n=normalize(frame*photo.tangent_normal);
        n=normalize(mix(n,detail_n,min(v.pbr.w*weight*0.64*imagery_fade,0.65)));
    }

    base=imagery_albedo(base,v,world_dx,world_dy);
    let l=normalize(g.light.xyz);
    let eye=normalize(g.view_dir.xyz);
    let h=normalize(l+eye);
    let nv=max(dot(n,eye),0.001);
    let nl=max(dot(n,l),select(0.0,0.16*max(-dot(n,l),0.0),v.leaf>0.5));
    let nh=max(dot(n,h),0.0);
    let vh=max(dot(eye,h),0.0);
    let f0=mix(vec3(select(0.04,0.02,kind==1u)),base,metallic);
    let f=fresnel(vh,f0);
    let spec=ggx(nh,rough)*smith(nv,nl,rough)*f/max(4.0*nv*nl,0.001);
    let diffuse=(vec3(1.0)-f)*(1.0-metallic)*base/PI;
    let visibility=terrain_visibility(v.pos,v.normal);
    let direct=(diffuse+spec)*nl*g.light.w*visibility*mix(mix(vec3(1.0,0.96,0.88),vec3(0.34,0.48,1.0),night),g.solar_color.rgb,g.solar_color.w);
    let hemi=mix(0.28,1.0,clamp(n.z*0.5+0.5,0.0,1.0));
    let indirect=base*g.ambient.rgb*ao*hemi;
    // Environment sky reflection is analytic; no sky capture or cubemap.
    let sky=mix(vec3(0.37,0.53,0.74),vec3(0.018,0.032,0.075),night);
    var reflection=fresnel(nv,f0)*sky*(1.0-rough)*0.46;
    if kind==1u {
        // Do not paint a bright blue sky fill into nadir water. Only
        // illumination geometry creates glint; Fresnel rises at low angles.
        reflection*=0.40;
        reflection+=sky*0.018+fresnel(nv,vec3(0.02))*sky*0.26;
    }
    let emission=v.emission_kind.xyz;
    let radiance=direct+indirect+reflection+emission;
    // Soft shoulder avoids specular clipping. Output attachment is sRGB.
    let exposed=max(radiance,vec3(0.0));
    let mapped=exposed/(vec3(1.0)+exposed*0.22);
    return vec4(clamp(mapped,vec3(0.0),vec3(1.0)),1.0);
}
@fragment fn fragment(v:Out)->@location(0) vec4<f32>{return shade(v);}
struct TerrainOutput{@location(0) color:vec4<f32>,@builtin(frag_depth) depth:f32}
@fragment fn terrain_fragment(v:Out)->TerrainOutput{
    // Exact pixel-center depth from the physical face plane, independent
    // of fixed-point edge setup and arbitrary drape triangulation.
    let p=v.depth_plane;
    var depth=v.clip.z;
    if p.w>0.0{depth=clamp(dot(p.xy,v.clip.xy-vec2(p.w))+p.z,0.0,1.0);}
    return TerrainOutput(shade(v),depth);
}
@fragment fn shadow_fragment()->@location(0) vec4<f32>{
    return vec4(0.0,0.0,0.0,0.32);
}
