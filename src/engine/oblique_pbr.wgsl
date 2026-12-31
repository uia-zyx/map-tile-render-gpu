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
};
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var diffuse_maps: texture_2d_array<f32>;
@group(0) @binding(2) var normal_rough_maps: texture_2d_array<f32>;
@group(0) @binding(3) var material_sampler: sampler;
@group(0) @binding(4) var sun_depth: texture_depth_2d;
@group(0) @binding(5) var sun_sampler: sampler_comparison;
@group(0) @binding(6) var imagery_map: texture_2d<f32>;
@group(0) @binding(7) var imagery_sampler: sampler;
fn light_coord(pos:vec3<f32>)->vec3<f32>{
    let q=pos.xy-g.light.xy/g.light.z*pos.z;
    return vec3((q-g.shadow_pos.xy)*g.shadow_pos.z,(pos.z-g.shadow_depth.x)*g.shadow_depth.y);
}
@vertex fn light_vertex(@location(0) pos:vec3<f32>)->@builtin(position) vec4<f32>{
    let q=light_coord(pos);
    return vec4(q.xy*2.0-1.0,q.z,1.0);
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
};
@vertex fn vertex(v: Vertex) -> Out {
    return Out(vec4(v.clip, 1.0), v.pos, v.normal, v.color, v.pbr, v.emission_kind, v.depth_plane, v.imagery);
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
    weight:f32,
};
fn photo_detail(pos:vec3<f32>,layer:i32,repeat_m:f32,mean:vec3<f32>,dx:vec2<f32>,dy:vec2<f32>,footprint:f32)->PhotoDetail{
    let uv=pos.xy/repeat_m;
    let lod=clamp(log2(max(1.0,footprint*256.0/repeat_m)),0.0,8.0);
    let weight=1.0-smoothstep(5.5,8.0,lod);
    if weight<=0.0{return PhotoDetail(vec3(1.0),vec3(0.0,0.0,1.0),0.7,0.0);}
    let other=vec2(-uv.y,uv.x)+vec2(0.29,0.71);
    let blend=0.20+0.60*smoothstep(-0.45,0.45,terrain_noise(pos,16,footprint).x);
    let gx=dx/repeat_m;let gy=dy/repeat_m;
    let rx=vec2(-gx.y,gx.x);let ry=vec2(-gy.y,gy.x);
    let a=textureSampleGrad(diffuse_maps,material_sampler,uv,layer,gx,gy).rgb;
    let b=textureSampleGrad(diffuse_maps,material_sampler,other,layer,rx,ry).rgb;
    let c=textureSampleGrad(normal_rough_maps,material_sampler,uv,layer,gx,gy);
    let d=textureSampleGrad(normal_rough_maps,material_sampler,other,layer,rx,ry);
    let na=c.xyz*2.0-1.0;let nb=d.xyz*2.0-1.0;
    // Inverse rotation maps the second tangent normal back to world XY.
    let rotated=vec3(nb.y,-nb.x,nb.z);
    return PhotoDetail(clamp(mix(a,b,blend)/mean,vec3(0.45),vec3(1.75)),normalize(mix(na,rotated,blend)),mix(c.w,d.w,blend),weight);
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
    let footprint=max(g.settings.y,max(length(world_dx.xy),length(world_dy.xy)));
    let footprint_xz=max(g.settings.y,max(length(world_dx.xz),length(world_dy.xz)));
    let footprint_yz=max(g.settings.y,max(length(world_dx.yz),length(world_dy.yz)));
    let kind=u32(v.emission_kind.w+0.5);
    let night=g.settings.x;
    var base=v.color;
    var n=normalize(v.normal);
    var rough=clamp(v.pbr.x,0.08,1.0);
    let metallic=clamp(v.pbr.y,0.0,1.0);
    let ao=clamp(v.pbr.z,0.0,1.0);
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
    } else if kind==6u {
        return vec4(imagery_albedo(base,v,world_dx,world_dy)*mix(vec3(1.0),vec3(0.16,0.23,0.39),night),1.0);
    }
    let grad=micro.yzw-n*dot(micro.yzw,n);
    n=normalize(n-grad*v.pbr.w);
    // Sample original licensed texture derivatives only on their compatible
    // horizontal material surfaces rather than steep or vertical surfaces.
    if g.settings.z>0.5 {
        var layer=-1;var repeat_m=1.0;var mean=vec3(1.0);
        if kind==2u&&n.z>0.65{layer=0;repeat_m=16.0;mean=vec3(0.169675,0.121652,0.025995);}
        if kind==3u&&n.z>0.65{layer=1;repeat_m=8.0;mean=vec3(0.147853,0.104576,0.059753);}
        if kind==4u&&n.z>0.65{layer=2;repeat_m=4.0;mean=vec3(0.433306,0.277922,0.159368);}
        if layer>=0 {
            let photo=photo_detail(v.pos,layer,repeat_m,mean,world_dx.xy,world_dy.xy,footprint);
            base*=mix(vec3(1.0),photo.albedo,photo.weight*0.39);
            rough=clamp(mix(rough,photo.roughness,photo.weight*0.32),0.08,1.0);
            let tangent=normalize(vec3(1.0,0.0,0.0)-n*n.x);
            let bitangent=cross(n,tangent);
            let detail_n=normalize(tangent*photo.tangent_normal.x+bitangent*photo.tangent_normal.y+n*photo.tangent_normal.z);
            n=normalize(mix(n,detail_n,min(v.pbr.w*photo.weight*0.48,0.60)));
        }
    }

    base=imagery_albedo(base,v,world_dx,world_dy);
    let l=normalize(g.light.xyz);
    let eye=normalize(g.view_dir.xyz);
    let h=normalize(l+eye);
    let nv=max(dot(n,eye),0.001);
    let nl=max(dot(n,l),0.0);
    let nh=max(dot(n,h),0.0);
    let vh=max(dot(eye,h),0.0);
    let f0=mix(vec3(0.04),base,metallic);
    let f=fresnel(vh,f0);
    let spec=ggx(nh,rough)*smith(nv,nl,rough)*f/max(4.0*nv*nl,0.001);
    let diffuse=(vec3(1.0)-f)*(1.0-metallic)*base/PI;
    let visibility=terrain_visibility(v.pos,v.normal);
    let direct=(diffuse+spec)*nl*g.light.w*visibility*mix(vec3(1.0,0.96,0.88),vec3(0.34,0.48,1.0),night);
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
