// PBR tile shader. Coordinates use a periodic world-space chart in projected
// metres so material patterns do not restart at tile borders.
struct Globals {
    light: vec4<f32>,
    view_dir: vec4<f32>,
    ambient: vec4<f32>,
    settings: vec4<f32>, // night, projected m/px, _, _
};
@group(0) @binding(0) var<uniform> g: Globals;
struct Vertex {
    @location(0) clip: vec3<f32>,
    @location(1) pos: vec3<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) color: vec3<f32>,
    @location(4) pbr: vec4<f32>, // roughness, metallic, AO, bump amplitude
    @location(5) emission_kind: vec4<f32>, // RGB emission, profile
};
struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) pos: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) color: vec3<f32>,
    @location(3) @interpolate(flat) pbr: vec4<f32>,
    @location(4) @interpolate(flat) emission_kind: vec4<f32>,
};
@vertex fn vertex(v: Vertex) -> Out {
    return Out(vec4(v.clip, 1.0), v.pos, v.normal, v.color, v.pbr, v.emission_kind);
}
const PI:f32 = 3.14159265359;
const TAU:f32 = 6.28318530718;
fn wave(pos: vec3<f32>, k: vec3<f32>) -> vec4<f32> {
    if length(k)*g.settings.y/256.0>=0.5{return vec4(0.0);}
    let a = TAU * dot(pos, k) / 256.0;
    let attenuation = 1.0 - smoothstep(0.12,0.5,length(k)*g.settings.y/256.0);
    // Signed scalar height plus its analytic derivatives (projected m).
    return vec4(sin(a), cos(a)*TAU*k/256.0)*attenuation;
}
// Seamless periodic value noise with an analytic surface derivative. The
// integer hash is stable even when a sibling uses a different texture origin.
fn lattice(p:vec2<i32>, period:i32)->f32{
    let cell=vec2<u32>(p)&vec2<u32>(u32(period-1));
    var h=cell.x*1664525u+cell.y*1013904223u+374761393u;
    h=(h^(h>>13u))*1274126177u;
    h=h^(h>>16u);
    return f32(h&65535u)/32767.5-1.0;
}
fn surface_noise(pos:vec2<f32>,period:i32)->vec3<f32>{
    let freq=f32(period)/256.0;
    if freq*g.settings.y>=0.5{return vec3(0.0);}
    let q=pos*freq;
    let cell=vec2<i32>(floor(q));
    let f=fract(q);
    let u=f*f*(3.0-2.0*f);
    let du=6.0*f*(1.0-f)*freq;
    let a=lattice(cell,period);let b=lattice(cell+vec2(1,0),period);
    let c=lattice(cell+vec2(0,1),period);let d=lattice(cell+vec2(1,1),period);
    let ab=mix(a,b,u.x);let cd=mix(c,d,u.x);
    let attenuation=1.0-smoothstep(0.12,0.5,freq*g.settings.y);
    return vec3(mix(ab,cd,u.y),mix(b-a,d-c,u.y)*du.x,(cd-ab)*du.y)*attenuation;
}
fn terrain_noise(pos:vec3<f32>,period:i32)->vec4<f32>{
    let n=surface_noise(pos.xy,period);return vec4(n,0.0);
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
@fragment fn fragment(v:Out)->@location(0) vec4<f32> {
    let kind=u32(v.emission_kind.w+0.5);
    let night=g.settings.x;
    var base=v.color;
    var n=normalize(v.normal);
    var rough=clamp(v.pbr.x,0.08,1.0);
    let metallic=clamp(v.pbr.y,0.0,1.0);
    let ao=clamp(v.pbr.z,0.0,1.0);
    var micro=vec4(0.0);
    // Water, grass, soil, masonry, and road use different height spectra.
    // These are analytic bump/normal maps, not a tinted copy of a 2D tile.
    if kind==1u { // water: two crossed wave trains
        micro=wave(v.pos,vec3(19.0,11.0,0.0))*0.55
              +wave(v.pos,vec3(-7.0,31.0,0.0))*0.21;
        base*=0.92+micro.x*0.055;
    } else if kind==2u { // foliage/grass
        micro=terrain_noise(v.pos,32)*0.46+terrain_noise(v.pos,64)*0.31+terrain_noise(v.pos,16)*0.26;
        base*=0.96+0.20*micro.x;
        rough=clamp(rough+micro.x*0.06,0.08,1.0);
    } else if kind==3u { // soil/terrain
        micro=terrain_noise(v.pos,32)*0.48+terrain_noise(v.pos,64)*0.30+terrain_noise(v.pos,8)*0.30;
        base*=0.94+micro.x*0.21;
    } else if kind==4u { // masonry, surface-aware vertical/roof pattern
        let up=abs(n.z);
        let roof=terrain_noise(v.pos,32);
        let xz=surface_noise(v.pos.xz,64);
        let yz=surface_noise(v.pos.yz,64);
        let side=mix(vec4(xz.x,xz.y,0.0,xz.z),vec4(yz.x,0.0,yz.y,yz.z),abs(n.x));
        micro=mix(side,roof,up)*0.45+wave(v.pos,vec3(0.0,0.0,82.0))*0.16*(1.0-up);
        base*=0.97+micro.x*0.14;
    } else if kind==5u { // asphalt: subtle granular roughness
        micro=terrain_noise(v.pos,64)*0.38+terrain_noise(v.pos,16)*0.13;
        base*=0.96+micro.x*0.15;
    } else if kind==6u { // deliberately unlit background/line cartography
        return vec4(base*mix(vec3(1.0),vec3(0.16,0.23,0.39),night),1.0);
    }
    let grad=micro.yzw-n*dot(micro.yzw,n);
    n=normalize(n-grad*v.pbr.w);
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
    let direct=(diffuse+spec)*nl*g.light.w*mix(vec3(1.0,0.96,0.88),vec3(0.34,0.48,1.0),night);
    let hemi=mix(0.28,1.0,clamp(n.z*0.5+0.5,0.0,1.0));
    let indirect=base*g.ambient.rgb*ao*hemi;
    // Environment sky reflection is analytic; no sky capture or cubemap.
    let sky=mix(vec3(0.37,0.53,0.74),vec3(0.018,0.032,0.075),night);
    var reflection=fresnel(nv,f0)*sky*(1.0-rough)*0.46;
    if kind==1u {
        reflection+=sky*0.18+fresnel(nv,vec3(0.02))*sky*0.55;
    }
    let emission=v.emission_kind.xyz;
    let radiance=direct+indirect+reflection+emission;
    // Soft shoulder avoids specular clipping. Output attachment is sRGB.
    let exposed=max(radiance,vec3(0.0));
    let mapped=exposed/(vec3(1.0)+exposed*0.22);
    return vec4(clamp(mapped,vec3(0.0),vec3(1.0)),1.0);
}
@fragment fn shadow_fragment()->@location(0) vec4<f32>{
    return vec4(0.0,0.0,0.0,0.32);
}
