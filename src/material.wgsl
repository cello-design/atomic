// Atomic's studio finishes. nm.xy encodes the two in-plane slopes of a smoothed
// vector mask, nm.z is its edge distance proxy. Geometry and alpha stay untouched.
fn highlight(x:f32, center:f32, width:f32)->f32 {
    let t=(x-center)/width;
    return exp(-t*t);
}
fn rot2(v:vec2<f32>, a:f32)->vec2<f32> {
    let c=cos(a);
    let s=sin(a);
    return vec2<f32>(v.x*c-v.y*s, v.x*s+v.y*c);
}
fn atomic_material(uv:vec2<f32>,nm:vec3<f32>, pigment:vec3<f32>, mode:f32, time_phase:f32, light_rad:f32)->vec3<f32>{
    if (mode>3.5){return atomic_exposure(uv,nm,pigment,mode,time_phase*2.617993878,light_rad);}
    let clock=1.65*sin(time_phase*2.617993878);
    let p=rot2(uv-vec2<f32>(0.5), -light_rad);
    let surf=rot2(nm.xy*2.0-vec2<f32>(1.0), -light_rad);
    let n=normalize(vec3<f32>(surf*2.5+0.44*p,1.0));
    let h=0.72*p.y-0.25*p.x+0.045*sin(p.x*7.0+clock)+n.y*0.47+n.x*0.24+0.055*sin(clock*1.7);
    let glint=dot(n.xy,vec2<f32>(-0.64,-0.77));
    let rim=pow(1.0-nm.z,1.6);
    let sheen=highlight(h,-0.185,0.026)+highlight(h,0.225,0.009)*0.65;
    let edge=0.85*highlight(glint,0.63,0.093)+0.38*highlight(glint,-0.61,0.11);
    var rgb=pigment;
    if(mode<1.5){
        let low=vec3<f32>(0.065,0.087,0.155);
        let blue=vec3<f32>(0.42,0.57,0.83);
        let white=vec3<f32>(0.99,1.0,0.995);
        let value=0.3+0.52*highlight(h,-0.22,0.205)+0.53*highlight(h,0.33,0.19)-0.44*highlight(h,0.065,0.07);
        rgb=mix(low,white,value)+blue*0.25*highlight(h,0.135,0.049);
        rgb=mix(rgb,white,clamp(0.7*sheen+edge,0.0,1.0));
        rgb=rgb*mix(white,pigment,0.56)+vec3<f32>(0.03,0.075,0.16)*rim;
    }else if(mode<2.5){
        let phase=0.66+h*0.73+p.x*0.52+sin(5.8*p.y+n.x*0.75)*0.13+0.07*clock;
        let spectral=vec3<f32>(0.53)+0.46*cos(6.28318*(vec3<f32>(phase)+vec3<f32>(0.00,0.69,0.36)));
        rgb=mix(vec3<f32>(0.15,0.055,0.46),spectral,0.72)+vec3<f32>(0.065,0.105,0.27);
        rgb*=0.85+glint*0.26+0.19*nm.z;
        rgb=mix(rgb,vec3<f32>(0.93,1.0,1.0),clamp(0.38*sheen+edge*0.9+rim*0.35,0.0,1.0));
        rgb*=mix(vec3<f32>(1.),pigment,0.45);
    }else{
        let light=clamp(0.50-h*0.82+glint*0.22+0.09*sin(6.*p.x-3.*p.y),0.,1.);
        let lava=mix(pigment*vec3<f32>(0.71,0.06,0.19),pigment,smoothstep(0.0,0.56,light));
        rgb=mix(lava,vec3<f32>(1.,0.86,0.29),smoothstep(0.5,1.,light));
        rgb+=vec3<f32>(0.6,0.4,0.12)*highlight(h,-0.26,0.086);
        rgb=mix(rgb,vec3<f32>(1.,0.96,0.76),clamp(0.72*edge+0.23*sheen,0.,1.));
    }
    return clamp(rgb,vec3<f32>(0.),vec3<f32>(1.));
}

// Low-contrast exposure studies. One light, a stable silhouette, no specular bands.
fn exposure_grain(uv: vec2<f32>) -> f32 {
    let q = fract(vec3<f32>(floor(uv * 720.).xyx)*vec3<f32>(0.1031,0.11369,0.13787));
    let p = q + dot(q,q.yzx+vec3<f32>(19.19));
    return fract((p.x+p.y)*p.z)-0.5;
}
fn atomic_exposure(uv: vec2<f32>, field: vec3<f32>, pigment: vec3<f32>, kind: f32, phase: f32, light_rad: f32) -> vec3<f32>{
    let xy=uv-vec2<f32>(.5);
    let grain=exposure_grain(uv);
    let direction=rot2(normalize(vec2<f32>(.61+.12*sin(phase),-.77+.12*cos(phase))), light_rad);
    let normal=field.xy*2.-vec2<f32>(1.);
    let side=dot(xy,direction);
    let slope=dot(normal,direction);
    let width=1.-clamp(field.z,0.,1.);
    var value=1.;
    if(kind<4.5){
        // Terminator. A grazing edge resolves into a matte disk.
        let n=normalize(vec3<f32>(2.*xy,sqrt(max(.0,1.-4.*dot(xy,xy)))));
        let light=dot(n,normalize(vec3<f32>(direction,.38+.11*sin(phase))));
        value=.20+.78*pow(smoothstep(-.57,.96,light),.64)+.07*slope;
        value+=.095*grain;
    }else if(kind<5.5){
        // A parallel, widely spaced density field. Fixed grain prevents shimmer.
        let a=dot(xy,vec2<f32>(.48,.88));
        let l=dot(xy,vec2<f32>(.88,-.48));
        let rate=42.+a*6.;
        let bands=.5+.5*cos(6.2831853*a*rate+.28*sin(phase));
        let occult=.5+.5*sin(12.*a+3.*l+.18*sin(phase));
        value=.82+.12*occult-.15*bands+.07*grain-.14*width;
        value*=.76+.24*smoothstep(-.6,.3,side);
    }else{
        // A restrained granular light source sampled through a soft aperture.
        let radius=length(xy);
        let r=radius*(1.+.045*sin(phase));
        value=.68+.32*(1.-smoothstep(.05,.5,r));
        let emission=pigment*value+vec3<f32>(1.,.72,.38)*.52*exp(-r*r*22.);
        return clamp(emission+.055*grain,vec3<f32>(0.),vec3<f32>(1.));
    }
    return clamp(pigment*value,vec3<f32>(0.),vec3<f32>(1.));
}
