//! Reproducible native input -> first Rune frame, excluding process start and GPU presentation.
//! Run in release mode on an idle machine. Each workspace is reached by its real shortcut.
use super::*;
use std::time::Instant;
use rune::{Env,Mods};

pub(super) fn sample(name:&str,mut values:Vec<u128>){
    values.sort_unstable();
    eprintln!("{name}: samples {} median_us {} p95_us {}",values.len(),values[values.len()/2],values[values.len()*95/100]);
}
pub(super) fn identity()->State{
    let root=std::env::temp_dir().join(format!("atomic-switch-{}",uuid::Uuid::new_v4()));
    let mut s=State::new(Document::new(&root.join("style.json"),crate::brand::style().unwrap()),true);
    editor::open(&mut s,root.join("atomic.json")).unwrap();
    editor::set_study(&mut s,crate::brand::board().unwrap()).unwrap();
    editor::focus(&mut s,Some("Symbol"),false).unwrap();
    s
}
#[test]
#[ignore="timing probe for optimized desktop builds"]
fn workspace_frame_cost(){
    let s=identity();
    let root=s.editor.file.parent().unwrap().to_path_buf();
    let mut app=crate::native_app(s).into_saved_state_runtime((1280.,820.),Env::new(true,1.));
    let rt=app.runtime_mut();
    rt.frame(0.);rt.frame(0.02);
    let mut results:[Vec<u128>;5]=Default::default();
    for rep in 0..33{
        for (i,ch) in ['2','3','4','5','1'].into_iter().enumerate(){
            let start=Instant::now();
            rt.key(KeyEvent{key:Key::Command(ch),mods:Mods::CMD});
            rt.frame(1./120.);
            let elapsed=start.elapsed().as_micros();
            assert_eq!(Some(rt.state.editor.tab),workspace::shortcut(&ch.to_string()));
            if rep>=3 { results[i].push(elapsed); }
            rt.frame(0.2);
        }
    }
    for (name,v) in ["System","Moodboard","Exports","Versions","Design"].into_iter().zip(results){sample(name,v)}
    let mut redraw=vec![];
    for rep in 0..65 {
        let start=Instant::now();
        rt.update(|s,_|s.editor.pan[0]+=1.);
        rt.frame(1./120.);
        if rep>=5 {redraw.push(start.elapsed().as_micros());}
    }
    sample("Pan",redraw);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
