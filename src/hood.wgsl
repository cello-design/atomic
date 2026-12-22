// A wave packet in the western profile of Mount Hood. All distances are in frame space.
fn mh_hash(p:vec2<f32>)->f32{
    var q=fract(vec3<f32>(p.xyx)*vec3<f32>(0.1031,0.11369,0.13787));
    q+=dot(q,q.yzx+vec3<f32>(19.19));
    return fract((q.x+q.y)*q.z);
}
fn mh_noise(p:vec2<f32>)->f32{
    let i=floor(p);let f=fract(p);let u=f*f*(3.-2.*f);
    return mix(mix(mh_hash(i),mh_hash(i+vec2<f32>(1.,0.)),u.x),
        mix(mh_hash(i+vec2<f32>(0.,1.)),mh_hash(i+vec2<f32>(1.,1.)),u.x),u.y);
}
fn mh_fbm(p:vec2<f32>)->f32{
    var v=p;var g=0.;var amplitude=0.52;
    for(var k=0;k<6;k+=1){
        g+=amplitude*mh_noise(v);
        v=mat2x2<f32>(1.63,1.24,-1.24,1.63)*v+vec2<f32>(12.8,1.9);
        amplitude*=0.493;
    }
    return g;
}
fn mh_ridge(x:f32)->f32{
    // Three shoulders, the split summit and the long eastern apron, seen from Portland.
    let u=x-0.476;
    let t=abs(u);
    var a=0.339+1.52*t;
    if u<0. {
        a=min(a,0.415+0.855*t);
        a=min(a,0.488+0.545*t);
        a-=0.012*exp(-pow(abs(t-0.231)*66.,2.));
        a+=0.009*exp(-pow(abs(t-0.184)*53.,2.));
    }else{
        a=min(a,0.349+0.83*t);
        a-=0.012*exp(-pow(abs(t-0.058)*70.,2.));
        a+=0.019*smoothstep(0.068,0.102,t);
        a=min(a,0.413+0.56*t);
        a=min(a,0.48+0.340*t);
    }
    a+=0.004*(mh_fbm(vec2<f32>(x*189.0,12.0))-.5)+0.010*(mh_fbm(vec2<f32>(x*67.,14.))-.5);
    return a;
}
fn mh_scree(uv:vec2<f32>)->f32{
    let p=uv-vec2<f32>(0.476,0.329);
    let d=length(p*vec2<f32>(1.48,1.));
    let bearing=atan2(p.x,p.y+0.042);
    let drift=mh_fbm(uv*vec2<f32>(57.,48.));
    let bend=mh_fbm(uv*vec2<f32>(21.,17.));
    let a=bearing+0.157*(bend-.5)+0.090*(drift-.5)+0.23*d;
    let veins=mh_fbm(vec2<f32>(a*13.,d*8.));
    let broken=mh_fbm(vec2<f32>(a*43.,d*35.));
    let fold=abs(veins-0.54);
    return fold*0.65+0.156*broken+(0.24*bend+0.155*drift)*smoothstep(.0,.135,d);
}
fn mh_terrain(uv:vec2<f32>,ridge:f32,phase:f32)->vec3<f32>{
    let dy=uv.y-ridge;
    let d=uv-vec2<f32>(.476,.339);
    let r=length(d*vec2<f32>(1.6,1.));
    let base=atomic_stop(1u);
    let ice=atomic_stop(2u);
    let glow=exp(-r*4.);
    let indigo=vec3<f32>(0.27,0.38,0.55);
    var sky=base*.60+indigo*(glow*.31+0.032*uv.y);
    sky+=indigo*.057*exp(-abs(dy)*19.);
    if dy< -.002 {return sky;}
    let v=mh_scree(uv);
    let h=mh_scree(uv+vec2<f32>(0.00084,-0.00018));
    let g=mh_scree(uv+vec2<f32>(0.003,0.001));
    let slope=0.48+(v-h)*13.+(v-g)*5.;
    let exposed=smoothstep(-.055,.037,d.x-.163*d.y+0.052*(mh_fbm(uv*27.)-.6));
    let shadow=1.-smoothstep(.004,.048,abs(d.x-0.43*d.y-.051));
    let snow=smoothstep(.2,.8,slope+0.50*exposed-.24*shadow-.26);
    let mist=exp(-abs(dy)*34.);
    let falloff=exp(-abs(dy)*8.1)*exp(-abs(d.x)*2.85);
    let halo=mix(indigo,ice,.59);
    let low=(0.10+0.27*exposed)*smoothstep(-.1,1.3,slope);
    let high=pow(clamp(snow,0.,1.),1.25);
    let value=falloff*(low+(.38+.51*exposed)*high);
    let tint=mix(indigo,ice,smoothstep(0.10,0.85,value));
    var mount=base*.65+tint*value*1.24+indigo*glow*.085;
    mount+=halo*(.20+.28*exposed)*exp(-abs(dy)*455.)*exp(-abs(d.x)*2.);
    mount=mix(mount,base*.6,smoothstep(.622,.86,uv.y));
    return mix(sky,mount,smoothstep(-0.00085,0.00085,dy));
}
fn mh_sq(x:f32)->f32{return x*x;}
fn mh_field(uv:vec2<f32>,phase:f32)->vec3<f32>{
    let ridge=mh_ridge(uv.x);
    let x=uv.x-.488;
    let centre=0.522+0.008*sin(phase);
    let envelope=exp(-mh_sq(x*5.45));
    let sky=mh_terrain(uv,ridge,phase);
    let warm=atomic_stop(4u);
    let grain=mh_hash(floor(uv*vec2<f32>(2460.,1537.)))-.5;
    // Samples of the real component of a Gaussian packet as its phase evolves.
    let pulse=.142*sin(phase);
    let arg=x*34.+pulse-.30;
    var wires=0.;
    var halo=0.;
    var thread=0.;
    for(var i=0;i<45;i+=1){
        let t=f32(i)/44.;
        let b=(t-.5);
        let p=x-b*.018;
        let w=exp(-mh_sq(p*(5.70-.78*t)));
        let a=arg+b*1.94+.18*b*cos(phase+2.1);
        let height=.323*w*(1.-.23*b);
        let at=centre+(.092+.072*w)*b-height*cos(a);
        let dydx=height*(34.*sin(a)+p*63.*cos(a));
        let dist=abs(uv.y-at)/sqrt(1.+.392*mh_sq(dydx));
        let k=(.25+.75*w)*(.15+.85*pow(1.-abs(2.*b),0.75));
        let antialias=0.00064;
        let light=exp(-mh_sq(dist/antialias));
        wires+=k*light;
        halo+=k*exp(-dist*116.);
        if i==0||i==44{thread+=exp(-mh_sq(dist/.00103));}
    }
    let window=smoothstep(.07,.25,uv.x)*(1.-smoothstep(.76,.93,uv.x));
    let level=(wires*.92+thread*.89)*window;
    let tint=mix(warm,vec3<f32>(1.,.138,.027),.68);
    let hot=vec3<f32>(1.,.80,.49);
    let trail=halo*window;
    let luminance=vec3<f32>(1.)-exp(-tint*level*vec3<f32>(1.68,1.29,.85)-vec3<f32>(1.,.138,.026)*.025*trail);
    var col=1.-(1.-sky)*(1.-luminance);
    col=mix(col,hot,smoothstep(1.1,5.,level)*.98);
    let falloff=clamp(1.0-0.56*length((uv-.5)*1.5),0.,1.);
    col+=grain*(.034+.076*clamp(col.r,0.,1.));
    return col*(.8+.2*falloff);
}
