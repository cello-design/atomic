//! Stage local reference material without writing it into the project.
//! Only an explicit pin copies originals. Only an approved proof changes artwork or tokens.
use crate::headless::Picker as _;
use super::*;
use crate::intake::{self,Study};
use crate::references::{self, Reference};
use crate::scene::{Id,Scene};
use std::collections::VecDeque;
use std::sync::mpsc::{self,Receiver,TryRecvError};
use std::time::Duration;
use std::path::Path;
mod mix;
mod panel;
use mix::Proof;
pub(super) use panel::overlay;

const LIMIT:usize=6;
const EXTENSIONS:&[&str]=&["png","jpg","jpeg","webp","json"];
#[derive(Clone,Debug)]
enum Input { Builtin(usize), Local(PathBuf) }
impl Input {
    fn read(&self)->Result<Study,String>{
        match self{Self::Builtin(n)=>intake::sample(*n), Self::Local(path)=>intake::analyze(path)}
    }
    fn pin(&self,root:&Path,digest:String,title:String)->Result<Reference,String> {
        let raw;
        let bytes=match self{
            Self::Builtin(n)=>intake::sample_bytes(*n)?.1,
            Self::Local(file)=>{raw=references::bytes(file)?;&raw[..]}
        };
        let file=references::identify(bytes)?;
        if file.split_once('.').map(|pair|pair.0)!=Some(digest.as_str()){return Err("Source changed. Add the file again to review it.".into())}
        let credit=if matches!(self,Self::Builtin(_)){"Generated for Atomic".into()}else{String::new()};
        let r=Reference{file,title,credit,note:String::new(),source:String::new(),adapter:"local".into(),use_basis:"design-reference".into(),..Default::default()};
        references::accept(root,&r,bytes)?;
        Ok(r)
    }
}
struct Source {
    input:Input,
    study:Study,
    pixels:Option<rune::Pixels>,
}
enum Arrival { Analyzed(Input,Box<Study>), Pinned(PathBuf, String, Reference) }
type Work=Receiver<Result<Arrival,String>>;
#[derive(Default)]
pub(super) struct Bank {
    pub(super) open:bool,
    hovering:bool,
    lift:f32,
    sources:Vec<Source>,
    queue:VecDeque<Input>,
    work:Option<Work>,
    proof:Option<Proof>,
    error:String,
    note:String,
}
impl Bank{
    fn busy(&self)->bool{self.work.is_some()||!self.queue.is_empty()}
    fn add(&mut self,input:Input,mut study:Study) {
        if self.sources.iter().any(|v|v.study.digest==study.digest){
            self.note="This reference is already here".into();return;
        }
        if self.sources.len()>=LIMIT {self.error=format!("Keep up to {LIMIT} references at once");return}
        let pixels=study.pixels.take().map(|(w,h,p)|rune::Pixels::from_rgba(w,h,p));
        self.sources.push(Source{input,study,pixels});
    }
    fn remove(&mut self,index:usize){
        if self.proof.is_none()&&index<self.sources.len(){
            self.sources.remove(index);
            self.error.clear();self.note.clear();
        }
    }
    fn next(&mut self){
        if self.work.is_some(){return}
        while let Some(input)=self.queue.pop_front(){
            let (tx,rx)=mpsc::sync_channel(1);
            match std::thread::Builder::new().name("atomic-intake".into()).spawn(move||{
                let result=input.read().map(|study|Arrival::Analyzed(input,Box::new(study)));
                let _=tx.send(result);
            }) {
                Ok(_)=>{self.work=Some(rx);return},
                Err(_)=>self.error="Could not start image analysis".into(),
            }
        }
    }
    fn queue(&mut self,files:impl IntoIterator<Item=Input>){
        self.open=true;self.proof=None;self.error.clear();self.note.clear();self.lift=0.;
        for input in files{
            if self.sources.len()+self.queue.len()+usize::from(self.work.is_some())>=LIMIT{
                self.error=format!("The bank holds {LIMIT} references. Remove one to add another.");break
            }
            self.queue.push_back(input);
        }
        self.next();
    }
    fn samples(&mut self){self.queue((0..3).map(Input::Builtin))}
}

pub(super) fn poll(s:&mut State,tx:&mut Tx)->bool{
    let e=&mut s.editor;
    let bank=&mut e.page.bank;
    let Some(work)=&bank.work else{return false};
    let event=match work.try_recv(){
        Err(TryRecvError::Empty)=>{tx.wake_after(Duration::from_millis(45));return false;}
        Err(_)=>Err("Reference analysis stopped".into()),
        Ok(result)=>result
    };
    bank.work=None;
    match event{
        Ok(Arrival::Analyzed(input,study))=>bank.add(input,*study),
        Ok(Arrival::Pinned(file,project_id,r))=>{
            if file!=e.file||project_id!=e.scene.project_id{
                bank.error="The active project changed. Pin from the original project.".into();
            }else if e.scene.media_refs.iter().any(|old|old.file==r.file){
                bank.note="Already on this moodboard".into();
            }else if e.scene.media_refs.len()>=references::LIMIT{
                bank.error="The moodboard is full".into()
            }else{
                bank.note="Pinned to Moodboard · Save to keep".into();
                let mut next=e.scene.clone();
                next.media_refs.push(r);
                let old=std::mem::replace(&mut e.scene,next);
                e.record(old);
                board::refresh_missing();
            }
        }
        Err(err)=>bank.error=err,
    }
    let b=&mut e.page.bank;
    b.next();
    if b.busy(){tx.wake_after(Duration::from_millis(45))}
    true
}

fn pin(s:&mut State,index:usize){
    let e=&mut s.editor;
    let b=&mut e.page.bank;
    if b.busy()||b.proof.is_some(){return}
    let Some(source)=b.sources.get(index).filter(|source|source.pixels.is_some()) else{return};
    let Some(root)=e.file.parent().filter(|p|!p.as_os_str().is_empty())else{b.error="Save this as an Atomic project first".into();return};
    if e.scene.media_refs.len()>=references::LIMIT{b.error="The moodboard is full".into();return;}
    if e.scene.media_refs.iter().any(|r|r.file.starts_with(&source.study.digest)){b.note="Already on this moodboard".into();return;}
    let (path,file,id)=(root.to_owned(),e.file.clone(),e.scene.project_id.clone());
    let (title,digest,input)=(source.study.title.clone(),source.study.digest.clone(),source.input.clone());
    b.error.clear();b.note.clear();
    let (tx,rx)=mpsc::sync_channel(1);
    match std::thread::Builder::new().name("atomic-pin".into()).spawn(move||{
        let _=tx.send(input.pin(&path,digest,title).map(|reference|Arrival::Pinned(file,id,reference)));
    }){
        Ok(_)=>b.work=Some(rx),
        Err(_)=>b.error="Could not start the image copy".into(),
    }
}

pub(super) fn open(s:&mut State,tx:&mut Tx){
    if s.editor.interacting(){return}
    s.shell.popup=None;s.shell.settings=false;s.shell.home.open=false;
    s.editor.page.comments.open=false;s.editor.ask=false;
    s.editor.page.bank.open=true;
    tx.blur();tx.instant();
}
pub(super) fn minimize(s:&mut State){
    let b=&mut s.editor.page.bank;
    b.open=false;b.hovering=false;b.lift=0.;
}
pub(super) fn toggle(s:&mut State,tx:&mut Tx){
    if s.editor.page.bank.open {minimize(s);tx.blur()} else{open(s,tx)}
}
pub(super) fn capture(s:&mut State,k:&KeyEvent,tx:&mut Tx)->bool{
    let bank=&mut s.editor.page.bank;
    if !bank.open||s.shell.settings{return false}
    if k.key==Key::Escape{
        if bank.proof.take().is_none(){minimize(s)}
        tx.blur();tx.instant();return true;
    }
    if bank.proof.is_some(){
        if !tx.key_repeat()&&k.key==Key::Enter&&(k.mods.cmd||k.mods.ctrl){apply(s);}
        return !matches!(k.key,Key::Tab)
    }
    false
}
fn files(s:&mut State){
    let dialog = rfd::FileDialog::new().set_title("Stage reference files")
        .add_filter("Images or design tokens",EXTENSIONS);
    crate::headless::ask(s, dialog, |d| d.select_files(), move |s, files| {
        s.editor.page.bank.queue(files.into_iter().map(Input::Local));
    });
}
pub(super) fn add_images(s:&mut State){files(s);}
pub(super) fn try_samples_now(s:&mut State){
    s.editor.page.bank.open=true;
    s.editor.page.bank.samples();
}
pub(super) fn try_samples(s:&mut State,tx:&mut Tx){
    open(s,tx);
    s.editor.page.bank.samples();
    tx.wake_after(Duration::from_millis(20));
}
fn board_sources(s:&mut State){
    let e=&mut s.editor;
    if let Some(root)=e.file.parent(){
        e.page.bank.queue(e.scene.media_refs.iter().map(|r|Input::Local(root.join("references").join(&r.file))));
    }
}
pub(super) fn drop_target(s:&State,root:El)->El{
    if s.shell.settings||s.shell.popup.is_some()||s.editor.page.bank.proof.is_some()&&s.editor.page.bank.open{return root}
    root.accepts_extensions(EXTENSIONS)
        .on_drop_hover(|s:&mut State,on,_|s.editor.page.bank.hovering=on)
        .on_drop_files(|s:&mut State,paths,tx|{
            s.editor.page.bank.hovering=false;
            if s.editor.interacting(){return}
            open(s,tx);
            s.editor.page.bank.queue(paths.iter().take(LIMIT+1).cloned().map(Input::Local));
            tx.wake_after(Duration::from_millis(20));
        })
}
fn release(s:&mut State,guide:bool){
    if s.editor.interacting(){return;}
    match Proof::begin(s,guide){
        Ok(proof)=>{let b=&mut s.editor.page.bank;b.proof=Some(proof);b.error.clear();b.note.clear();}
        Err(err)=>s.editor.page.bank.error=err
    }
}
fn apply(s:&mut State){
    let Some(proof)=s.editor.page.bank.proof.take() else{return};
    match proof.accept(s){
        Ok(())=>{
            let guide=proof.guide;
            let b=&mut s.editor.page.bank;
            b.note.clear();b.error.clear();b.open=false;
            s.status=if guide{"Design system updated · Save to refresh the guide"}else{"Selection updated · Undo or review in Versions"}.into();
            s.tone=Tone::Good;
            workspace::switch(s,if guide{workspace::Tab::System}else{workspace::Tab::Design});
        }
        Err(err)=>{let b=&mut s.editor.page.bank;b.error=err;b.proof=Some(proof)}
    }
}
pub(super) fn preview(s:&mut State,guide:bool){
    let b=&mut s.editor.page.bank;
    b.open=true;
    for i in 0..3{
        if let Ok(study)=intake::sample(i){b.add(Input::Builtin(i),study);}
    }
    if guide{release(s,true)}
}
