//! Mix only the roles the designer has enabled. A preview owns its input snapshot.
use super::*;
use crate::scene::Node;
use crate::ramp::{Ramp, Stop};
use std::collections::HashSet;

pub(super) const INK_ROLE:usize=0;
pub(super) const ACCENT:usize=1;
pub(super) const LIGHT:usize=2;
pub(super) const PAPER:usize=3;
pub(super) const TYPE:usize=4;
pub(super) const ROLES:[&str;5]=["Ink","Accent","Light","Paper","Type"];

pub(super) struct Proof {
    pub guide:bool,
    pub selected:Vec<Id>,
    project_id:String,
    file:PathBuf,
    originals:Vec<(Id,Node)>,
    pub specimen:bool,
    pub base:StylePack,
    pub before:Scene,
    pub after:Scene,
    pub pack:StylePack,
    pub enabled:[bool;5],
    pub allowed:[bool;5],
    pub chosen:[usize;5],
    pub comparing:bool,
    pub error:String,
    pub changed:usize,
}
pub(super) fn face(study:&Study,role:&str)->String{
    if let Some(style)=&study.style && let Some(t)=style.typography.role(role){
        return t.family.clone();
    }
    let (display,text,mono)=FONT_PAIRINGS[study.pair];
    match role{"display"|"headline"=>display,"mono"=>mono,_=>text}.into()
}
fn raw(f:&str)->[u8;3]{parse_hex(f).unwrap_or([0;3])}
fn nearest(fill:&str,p:&Palette)->usize{
    match fill{
        "bg"|"surface"=>PAPER,
        "ink"|"muted"|"border"|"on_accent"=>INK_ROLE,
        "accent"|"danger"=>ACCENT,
        _=>{
            let src=oklab(raw(fill));
            [("ink",INK_ROLE),("accent",ACCENT),("bg",PAPER),("surface",PAPER)].into_iter()
                .map(|(role,i)|{
                    let peer=oklab(p.rgb(role));
                    let delta=(0..3).map(|c|(src[c]-peer[c]).powi(2)).sum::<f64>();
                    (i,delta)
                }).min_by(|a,b|a.1.total_cmp(&b.1)).unwrap().0
        }
    }
}
fn mix(a:&str,b:&str,k:f64)->String{
    let (aa,bb)=(raw(a),raw(b));
    to_hex(std::array::from_fn(|i|((aa[i] as f64)*(1.-k)+(bb[i] as f64)*k).round() as u8))
}
fn foreground(bg:&str)->String{
    if contrast_ratio(raw(bg),[255;3])>contrast_ratio(raw(bg),[0;3]){"#ffffff"}else{"#000000"}.into()
}
fn paper_color(study:&Study)->&str {
    if study.style.is_none() && rel_luminance(raw(&study.paper))<rel_luminance(raw(&study.ink)){
        &study.ink
    }else{&study.paper}
}
fn ink_color(study:&Study)->&str {
    if study.style.is_none() && rel_luminance(raw(&study.paper))<rel_luminance(raw(&study.ink)){
        &study.paper
    }else{&study.ink}
}
pub(super) fn color(study:&Study,role:usize)->&str{
    match role{PAPER=>paper_color(study),INK_ROLE=>ink_color(study),ACCENT=>&study.accent,_=>&study.glow}
}
impl Proof{
    pub fn begin(s:&State,guide:bool)->Result<Self,String>{
        let e=&s.editor;
        let b=&e.page.bank;
        if b.busy(){return Err("Let the references finish loading".into())}
        if b.sources.is_empty(){return Err("Add at least one reference".into())}
        let selection=e.selection();
        if selection.is_empty()&&!guide{return Err("Select a frame or layer first".into())}
        let scope=e.scene.scope(&selection);
        if selection.iter().any(|id|!scope.contains(id)){return Err("Select the artwork again".into())}
        if !guide&&scope.iter().any(|id|e.is_locked(*id)){return Err("A selected layer is busy".into())}
        let originals=scope.iter().map(|&id|(id,e.scene.nodes[id].clone())).collect();
        let specimen=e.scene.order.is_empty();
        let before=if specimen{
            let scene=crate::brand::board()?;
            let frame=scene.order.iter().copied().find(|i|scene.nodes[*i].label()=="Compact")
                .or_else(||scene.order.first().copied()).ok_or("Missing specimen")?;
            scene.subset(&[frame])
        }else if selection.is_empty(){
            let frame=e.scene.order.iter().copied().find(|&i|e.scene.nodes[i].is_frame());
            frame.map(|i|e.scene.subset(&[i])).unwrap_or_else(||e.scene.clone())
        }else{e.scene.subset(&selection)};
        let mut allowed=[guide;5];
        for n in before.nodes.values(){
            allowed[nearest(&n.fill,&s.pack().palette)]=true;
            if let Some(g)=&n.gradient{for stop in &g.stops{allowed[nearest(&stop.color,&s.pack().palette)]=true;}}
            if !n.is_frame()&&n.text.is_none(){allowed[LIGHT]=true}
            if n.text.is_some(){allowed[TYPE]=true}
        }
        let last=b.sources.len()-1;
        let mut proof=Self{
            guide,selected:selection,project_id:e.scene.project_id.clone(),file:e.file.clone(),
            originals,specimen,after:before.clone(),before,pack:s.pack().clone(),base:s.pack().clone(),
            enabled:allowed,allowed,chosen:[0,1.min(last),1.min(last),2.min(last),2.min(last)],
            comparing:false,error:String::new(),changed:0,
        };
        proof.remix(&b.sources);
        Ok(proof)
    }
    pub fn remix(&mut self,sources:&[Source]){
        self.comparing=false;self.error.clear();self.changed=0;
        self.pack=self.base.clone();self.after=self.before.clone();
        if let Err(err)=self.calculate(sources){
            self.error=err;
            self.pack=self.base.clone();self.after=self.before.clone();
        }
    }
    fn calculate(&mut self,sources:&[Source])->Result<(),String>{
        let read=|i:usize|&sources[self.chosen[i]].study;
        let colors=|i:usize|color(read(i),i);
        let enabled=self.enabled;
        let p=&mut self.pack;
        if self.guide{
            let a=&mut p.palette;
            if enabled[INK_ROLE]{a.ink=colors(INK_ROLE).into();}
            if enabled[PAPER]{
                a.bg=colors(PAPER).into();
                a.surface=mix(&a.bg,&a.ink,0.04);
                p.scene3d.world_bg=a.bg.clone();
                if contrast_ratio(raw(&a.bg),raw(&a.muted))<3.{
                    a.muted=mix(&a.ink,&a.bg,0.22);
                    if contrast_ratio(raw(&a.bg),raw(&a.muted))<3.{a.muted=a.ink.clone();}
                }
            }
            if enabled[ACCENT]{
                a.accent=colors(ACCENT).into();
                if contrast_ratio(raw(&a.accent),raw(&a.on_accent))<4.5{a.on_accent=foreground(&a.accent)}
            }
            if enabled[LIGHT]{
                let light=read(LIGHT);
                p.shader.get_or_insert_with(Default::default).tint=light.glow.clone();
                if let Some(style)=&light.style{
                    p.scene3d.key_temp_k=style.scene3d.key_temp_k.clone();
                    p.scene3d.key_fill_ratio=style.scene3d.key_fill_ratio.clone();
                }else{
                    let [r,_,b]=raw(&light.glow);
                    p.scene3d.key_temp_k=(6500i64+(i64::from(b)-i64::from(r))*14).clamp(3000,9000).into();
                }
            }
            if enabled[TYPE]{
                for (role,t) in REQUIRED_TYPE_ROLES.into_iter().zip(p.typography.roles_mut()){
                    t.family=face(read(TYPE),role);
                }
            }
            self.changed=usize::from(*p!=self.base);
        }
        let paint=|fill:&mut String|{
            let role=nearest(fill,&p.palette);
            if enabled[role]{*fill=colors(role).into();}
        };
        for &id in &self.after.order{
            let n=&mut self.after.nodes[id];
            if !self.guide{
                paint(&mut n.fill);
                if let Some(g)=&mut n.gradient{
                    for t in &mut g.stops{paint(&mut t.color);}
                }
                if enabled[LIGHT]&&!n.is_frame()&&n.text.is_none(){
                    let light=read(LIGHT);
                    let base=p.palette.get(&n.fill).unwrap_or(&n.fill);
                    let shine=mix(base,&light.glow,0.42);
                    let shadow=mix(base,"#070d18",0.3);
                    let body=n.fill.clone();
                    n.set_finish(crate::finish::Finish::Flat);
                    n.gradient=Some(Ramp{radial:false,degrees:light.angle,stops:[
                        (0.,shadow),(0.55,body.clone()),(0.83,shine),(1.,body)
                    ].into_iter().map(|(offset,color)|Stop{offset,color}).collect()});
                }
            }
            if enabled[TYPE] && let Some(text)=&mut n.text {
                if !self.guide{
                    let f=face(read(TYPE),&text.role);
                    text.family=if p.typography.role(&text.role).is_some_and(|role|role.family==f){None}else{Some(f)};
                }
                n.d=text.outline(p)?;
            }
        }
        if enabled[TYPE]{crate::arrangement::reflow_all(&mut self.after)?;}
        self.after.validate()?;
        if !self.guide{
            self.changed=self.after.order.iter().filter(|&&id|self.after.nodes[id]!=self.before.nodes[id]).count();
        }
        Ok(())
    }
    pub fn accept(&self,s:&mut State)->Result<(),String>{
        if !self.error.is_empty(){return Err(self.error.clone())}
        if self.changed==0{return Err("Enable a part that changes the preview".into())}
        let e=&s.editor;
        if e.file!=self.file||e.scene.project_id!=self.project_id||self.base!=*s.pack(){
            return Err("The project or tokens changed. Start a fresh preview.".into());
        }
        if e.interacting()||e.selection()!=self.selected
            ||e.scene.scope(&self.selected).into_iter().ne(self.originals.iter().map(|(i,_)|*i))
            ||self.originals.iter().any(|(id,n)|e.scene.nodes.get(*id)!=Some(n)||e.is_locked(*id)){
            return Err("The selection changed or is busy. Preview again.".into());
        }
        if self.guide{
            if self.pack.contrast().iter().any(|c|!c.passes()){return Err("Adjust the sources until all contrast checks pass".into())}
            if let Some(problem)=self.pack.validate().into_iter().next(){return Err(problem)}
            if e.scene.order.iter().any(|&id|e.is_locked(id)){return Err("A collaborator is editing this project".into())}
            if self.base.typography!=self.pack.typography{editor::type_tool::rebound(e,&self.pack)?;}
            project::checkpoint(s,"before-guide")?;
            if !s.set(self.pack.clone()){return Err(s.status.clone())}
            return Ok(())
        }
        let mut next=e.scene.clone();
        let targets=self.after.order.iter().copied().collect::<HashSet<_>>();
        for &id in &self.after.order{
            let mut n=self.after.nodes[id].clone();
            // Subsetting for rendering removes unselected parents and partial group prefixes.
            // Preserve both on the live layer.
            n.parent=next.nodes[id].parent;
            n.groups=next.nodes[id].groups.clone();
            next.nodes[id]=n;
        }
        e.prepare_geometry(&mut next)?;
        let changed=next.order.iter().copied().filter(|&id|next.nodes[id]!=e.scene.nodes[id]).collect::<Vec<_>>();
        if changed.is_empty(){return Err("Nothing changed".into())}
        if changed.iter().any(|id|!targets.contains(id)){
            return Err("Layout moves other layers. Select the entire frame to include them.".into())
        }
        for &id in &self.after.order{
            let mut n=next.nodes[id].clone();
            n.parent=self.after.nodes[id].parent;
            n.groups=self.after.nodes[id].groups.clone();
            if n!=self.after.nodes[id]{return Err("Layout changed. Preview the entire frame.".into())}
        }
        project::protect_change(s,"before-references",&next,&changed,&self.after.order)?;
        let e=&mut s.editor;
        let old=std::mem::replace(&mut e.scene,next);
        e.record(old);e.sequence=None;
        Ok(())
    }
}

