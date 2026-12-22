//! Search, conversation and scoped changes share one edit buffer.
use super::*;
use crate::scene::Id;
use crate::voice::Dictation;
use std::time::Duration;
use agent::RunKind;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub(super) enum Intent { #[default] Find, Chat, Act }
use Intent::*;
#[derive(Default)]
pub(super) struct Line {
    pub intent:Intent,
    pub scope:Vec<Id>,
    pub owner:u64,
    pub bridge:bool,
    pub warning:Option<String>,
    pub recording:Option<Dictation>,
    pub status:&'static str,
    pub comment:Option<String>,
}
impl Line {
    pub(super) fn looking(&self)->bool{self.intent==Find}
    pub(super) fn placeholder(&self)->&'static str{
        match self.intent {
            Find=>"Search commands, projects, and layers…",
            Chat=>"Ask about color, contrast, type or dimensions…",
            Act=>if self.bridge{"Describe an edit for an external agent…"}else{"Describe the edit to preview…"},
        }
    }
}
pub(super) fn set(s:&mut State,mode:Intent,tx:&mut Tx){
    if let Some(p)=s.shell.popup.as_mut(){
        p.line.intent=mode;
        p.line.warning=None;
        p.highlight=0;
        tx.focus("command-query",false);
        tx.instant();
    }
}
pub(super) fn cycle(s:&mut State,back:bool,tx:&mut Tx){
    let Some(p)=&s.shell.popup else{return};
    let intent=match (p.line.intent,back){(Find,false)|(Act,true)=>Chat,(Chat,false)|(Find,true)=>Act,_=>Find};
    set(s,intent,tx)
}
pub(super) fn submit(s:&mut State,tx:&mut Tx){
    let Some(p)=s.shell.popup.as_ref() else{return};
    if p.line.recording.is_some(){voice(s,tx);return;}
    if s.editor.pending.is_some(){agent::review(s,tx);return;}
    let fail=if p.line.owner!=s.tab_id||p.line.scope!=s.editor.selection(){
        Some("Selection changed. Reopen search on the intended layers.")
    }else if p.line.scope.is_empty(){Some("Select a frame or layer first.")}
    else if p.query.text.trim().is_empty(){Some("Enter a request or try a suggestion.")}
    else{None};
    if let Some(why)=fail{
        s.shell.popup.as_mut().unwrap().line.warning=Some(why.into());
        tx.focus("command-query",false);
        return;
    }
    let text=p.query.text.trim().to_string();
    let kind=match p.line.intent {
        Chat=>RunKind::Chat,Act if p.line.bridge=>RunKind::Bridge,Act=>RunKind::Act,Find=>return,
    };
    s.editor.page.comment_origin=p.line.comment.clone();
    match agent::launch(s,kind,&text){
        Ok(())=>{ dismiss(s,tx); design(s);tx.wake_after(Duration::from_millis(12)); }
        Err(err)=>{s.editor.page.comment_origin=None;if let Some(p)=s.shell.popup.as_mut(){p.line.warning=Some(err);tx.focus("command-query",false);}}
    }
}
fn voice(s:&mut State,tx:&mut Tx){
    let Some(p)=s.shell.popup.as_mut() else{return};
    p.line.warning=None;
    if let Some(v)=p.line.recording.as_mut(){
        v.stop();
    }else{
        match Dictation::start(){
            Ok(v)=>{p.line.status=v.status();p.line.recording=Some(v);}
            Err(err)=>{p.line.warning=Some(err);}
        }
    }
    tx.wake_after(Duration::from_millis(60));
    tx.focus("command-query",false);
}
pub(super) fn cancel_voice(s:&mut State)->bool{
    if let Some(mut mic)=s.shell.popup.as_mut().and_then(|p|p.line.recording.take()){
        mic.cancel();return true;
    }
    false
}
fn merge(text:&str,words:&str)->String{
    let transcript=words.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.trim().is_empty(){transcript}else{format!("{} {transcript}",text.trim_end())}
}
pub(in crate::view::navigation) fn poll(s:&mut State,tx:&mut Tx)->bool{
    let Some(p)=s.shell.popup.as_mut() else{return false};
    let Some(mic)=p.line.recording.as_mut()else{return false};
    if p.line.owner!=s.tab_id {
        mic.cancel();
        p.line.recording=None;
        return true;
    }
    if let Some(result)=mic.poll(){
        p.line.recording=None;
        match result{
            Ok(words)=>{
                let text=merge(&p.query.text,&words);
                if text.len()>8192{p.line.warning=Some("Transcript exceeds 8 KB. Try a shorter take.".into());}
                else{p.query=TextEdit::new(&text);p.line.warning=None;}
            }
            Err(msg)=>p.line.warning=Some(msg),
        }
        // A spoken request is always editable before entering the action path.
        tx.focus("command-query",false);
        return true;
    }
    let changed=p.line.status!=mic.status();
    p.line.status=mic.status();
    tx.wake_after(Duration::from_millis(80));
    changed
}
pub(super) fn hint(s:&State,p:&Popup)->El{
    let active=s.editor.pending.as_ref();
    let chat=p.line.intent==Chat;
    let scope=agent::target_name(&s.editor);
    let mut top=row().h(41.).gap(8.).px(6.).center_y()
        .child(glyph(LOCK,0xf69a71)).child(label(scope,13.,610.,INK).grow(1.).min_w(0.).truncate())
        .child(label(if chat{"Read only"}else{"Preview before applying"},12.,500.,DIM));
    if !chat&&active.is_none(){
        top=top.child(button("request-channel",if p.line.bridge{"External agent"}else{"Instant"},Kind::Selected,true,|s|{
            if let Some(p)=s.shell.popup.as_mut(){p.line.bridge=!p.line.bridge;}
        }).h(26.).px(9.));
    }
    let body=col().h(101.).px(4.).gap(5.).child(top);
    if let Some(job)=active{
        return body.child(button("review-in-flight",if job.ready(){"Review response"}else{"View current request"},Kind::Selected,true,|s|{s.editor.ask=true;s.shell.popup=None;}));
    }
    if !chat&&p.line.bridge{
        return body.child(label("Writes a numbered request to .atomic-session/ for an external agent.",13.,480.,DIM).px(8.).h(36.));
    }
    let multi = s.editor.selection().len() >= 2;
    let samples=if chat{["Which colors are in use?","Check contrast","Show dimensions"]}
        else if multi{["Tidy","Align center","Wrap in frame"]}
        else{["Use accent","Try Alloy","Make variant"]};
    let mut suggestions=row().center_y().h(36.).gap(6.);
    for (i,sample) in samples.into_iter().enumerate(){
        suggestions=suggestions.child(el().key(format!("sample-{i}")).role("button").label(sample).focusable(true)
            .h(31.).px(10.).center().radius(8.).fill(c(0x252b32)).hover(c(0x34404c))
            .on_press(move|s:&mut State,tx:&mut Tx|{
                if let Some(p)=s.shell.popup.as_mut(){
                    p.query=TextEdit::new(sample);
                    p.line.warning=None;
                    tx.focus("command-query",false);
                }
            }).child(label(sample,13.,510.,0xc7d4e1)));
    }
    body.child(suggestions)
}
pub(super) fn footer(s:&State,p:&Popup)->El{
    let active=p.line.recording.is_some();
    let mut group=row().gap(1.).center_y().radius(10.).fill(c(0x101317)).px(3.).h(36.);
    for (mode,title) in [(Find,"Find"),(Chat,"Chat"),(Act,"Act")]{
        let on=p.line.intent==mode;
        group=group.child(el().key(format!("intent-{title}")).role("button").focusable(true).label(title)
            .px(12.).h(28.).radius(8.).center()
            .fill(c(if on{if mode==Act{0xff895d}else{0xe8edf4}}else{0x101317}))
            .hover(c(if on{if mode==Act{0xffb093}else{0xffffff}}else{0x343a42}))
            .on_press(move|s:&mut State,tx:&mut Tx|set(s,mode,tx))
            .child(label(title,13.,if on{640.}else{490.},if on{0x14171b}else{0xc4cdd8})));
    }
    let description=if active{p.line.status}else if p.line.looking(){"Tab filters   Enter selects"}else if s.editor.pending.is_some(){"Review current request"}else if p.line.intent==Chat{"Enter to ask locally"}else if p.line.bridge{"Enter to send"}else{"Enter to preview"};
    let mut footer=row().h(48.).px(5.).center_y().gap(8.).child(group)
        .child(label(description,12.,500.,if active{0xffac7c}else{DIM}).grow(1.).min_w(0.).truncate())
        .child(chrome::icon("voice",if active{"Stop Hex and insert transcript"}else{"Dictate with Hex"},if active{STOP}else{VOICE},active,voice).size(34.,34.));
    if !p.line.looking()&&!active {
        footer=footer.child(chrome::icon("submit-run","Send request",SEND,true,submit).size(34.,34.));
    }
    footer
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn voice_inserts_single_line_text_only(){
        assert_eq!(merge("Use","  accent \n  on this   "),"Use accent on this");
        assert_eq!(merge("","Move by 12"),"Move by 12");
    }
}
