//! Shared annotations live next to a project, separate from private drafts and
//! from the visual undo stack. Opening a comment cannot execute its text.
use super::*;
use crate::discussion::{Event,Log};
use crate::journal::JournalEntry;
use rune::TextEdit;
use std::{time::{Duration,SystemTime,UNIX_EPOCH},sync::mpsc};
use std::path::Path;
const AUTHOR:&str=if cfg!(target_os="macos"){"Mac"}else if cfg!(windows){"PC"}else{"Desktop"};
#[derive(Debug,Clone,Copy,PartialEq,Eq,Default)]
enum Filter { #[default] All, Questions, Edits, Resolved, Agent }
/// Most agent steps the panel reads from `.atomic-journal/steps.jsonl`.
const STEP_LIMIT:usize=60;
type Scan=(usize,Result<Log,String>,Vec<JournalEntry>);
#[derive(Default)]
pub(super) struct Panel {
    pub(super) log:Log,
    pub(super) open:bool,
    pub(super) unread:bool,
    pub(super) parked:bool,
    draft:TextEdit,
    reply:Option<String>,
    filter:Filter,
    owner:String,
    error:Option<String>,
    next:f64,
    generation:usize,
    last_stamp:Option<[(u128,u64);3]>,
    scan:Option<mpsc::Receiver<Scan>>,
    /// Agent steps from the project's step journal, newest first (read-only here).
    steps:Vec<JournalEntry>,
    /// `at_ms` of the expanded agent step rows.
    expanded:std::collections::HashSet<u64>,
}
fn now()->u64 {SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64}
fn age(when:u64)->String{
    let delta=now().saturating_sub(when)/1000;
    match delta{0..=59=>"Just now".into(),60..=3599=>format!("{}m ago",delta/60),3600..=86399=>format!("{}h ago",delta/3600),_=>format!("{}d ago",delta/86400)}
}
fn root(e:&editor::Editor)->Result<&Path,String>{e.file.parent().filter(|p|!p.as_os_str().is_empty()).ok_or_else(||"Open a project first".into())}
/// Project folder that holds `.atomic-journal` (pages live in a subfolder of it).
fn journal_root(file:&Path)->Option<std::path::PathBuf>{
    crate::pages::project_root_for(file).or_else(||file.parent().map(Path::to_path_buf)).filter(|p|!p.as_os_str().is_empty())
}
fn read_steps(file:&Path)->Vec<JournalEntry>{
    journal_root(file).map(|r|crate::journal::read_recent_steps(&r,STEP_LIMIT)).unwrap_or_default()
}
fn path_stamp(p:&Path)->(u128,u64){
    std::fs::metadata(p).map(|m|{
        let mt=m.modified().ok().and_then(|t|t.duration_since(UNIX_EPOCH).ok()).map_or(0,|d|d.as_nanos());
        (mt,m.len())
    }).unwrap_or((0,0))
}
fn poll_stamp(dir:&Path,file:&Path)->[(u128,u64);3]{
    let steps=journal_root(file).map(|r|path_stamp(&r.join(".atomic-journal").join("steps.jsonl"))).unwrap_or((0,0));
    [path_stamp(&dir.join(".atomic-comments")),path_stamp(&dir.join("discussion.jsonl")),steps]
}
pub(super) fn load(e:&mut editor::Editor){
    let last_stamp=e.file.parent().filter(|p|!p.as_os_str().is_empty()).map(|d|poll_stamp(d,&e.file));
    let mut panel=Panel{owner:e.scene.project_id.clone(),steps:read_steps(&e.file),last_stamp,..Default::default()};
    match root(e).and_then(|d|Log::load(d,&e.scene.project_id)){
        Ok(log)=>panel.log=log,Err(err)=>panel.error=Some(err),
    }
    e.page.comments=panel;
}
pub(super) fn poll(s:&mut State,t:f64,tx:&mut Tx)->bool{
    let e=&mut s.editor;
    if e.page.comments.owner!=e.scene.project_id{
        load(e);
        return true;
    }
    let visible=e.page.comments.open;
    let c=&mut e.page.comments;
    let mut dirty=false;
    if let Some(rx)=&c.scan{
        use mpsc::TryRecvError::*;
        match rx.try_recv(){
            Ok((generation,result,steps))=>{
                c.scan=None;
                if steps!=c.steps{c.steps=steps;dirty=true;}
                // A peer or a local post can race a directory scan. Keep the newer state.
                if generation==c.generation{
                    match result {
                        Ok(log) if log.all().len()>c.log.all().len()=>{
                            let new_ids:std::collections::HashSet<&str>=log.all().iter().map(|ev|ev.id.as_str()).collect();
                            if c.log.all().iter().all(|old|new_ids.contains(old.id.as_str())){
                                c.log=log;c.unread=!visible;c.generation+=1;dirty=true;
                            }
                        }
                        Err(msg) if c.error.as_ref()!=Some(&msg)=>{c.error=Some(msg);dirty=true;}
                        _=>{}
                    }
                }
            }
            Err(Disconnected)=>c.scan=None,
            Err(Empty)=>tx.wake_after(Duration::from_millis(100)),
        }
    }
    if c.parked {
        return dirty;
    }
    if visible||e.peer.is_some()||e.session.is_some(){
        tx.wake_after(Duration::from_millis(1100));
        if c.scan.is_none()&&t>=c.next&&let Some(root)=e.file.parent(){
            c.next=t+1.1;
            let stamp=poll_stamp(root,&e.file);
            if c.last_stamp==Some(stamp){
                return dirty;
            }
            c.last_stamp=Some(stamp);
            let dir=root.to_owned();
            let file=e.file.clone();
            let project=c.owner.clone();
            let version=c.generation;
            let (sender,rx)=mpsc::sync_channel(1);
            if std::thread::Builder::new().name("atomic-comments".into()).spawn(move||{
                let _=sender.send((version,Log::load(&dir,&project),read_steps(&file)));
            }).is_ok(){
                c.scan=Some(rx);
                tx.wake_after(Duration::from_millis(80));
            }
        }
    }
    dirty
}
pub(super) fn receive(e:&mut editor::Editor,event:Event)->Result<bool,String>{
    if event.project!=e.scene.project_id||e.page.comments.owner!=e.scene.project_id{return Ok(false);}
    let dir=root(e)?.to_owned();
    let panel=&mut e.page.comments;
    let added=panel.log.push(&dir,event)?;
    if added{panel.unread=!panel.open;panel.generation+=1;}
    Ok(added)
}
pub(super) fn toggle(s:&mut State,tx:&mut Tx){
    if s.editor.interacting(){return;}
    bank::minimize(s);
    if s.editor.tab!=workspace::Tab::Design{workspace::switch(s,workspace::Tab::Design);}
    let panel=&mut s.editor.page.comments;
    panel.open=!panel.open;
    if panel.open {
        s.editor.ask=false;
        panel.unread=false;panel.next=0.;
        tx.focus("comment-text",false);
    }else{
        tx.blur();
    }
    tx.instant();
}
pub(super) fn capture(s:&mut State,k:&KeyEvent,tx:&mut Tx)->bool{
    if s.editor.tab!=workspace::Tab::Design||s.shell.settings{return false;}
    let panel=&mut s.editor.page.comments;
    if k.key==Key::Escape && panel.open{
        if panel.reply.take().is_some(){tx.focus("comment-text",false);}else{toggle(s,tx);}
        return true;
    }
    if !tx.text_focused()&& !k.mods.cmd && !k.mods.ctrl && !k.mods.alt && !k.mods.shift && editor::controls::shortcut_char(&k.key)==Some('c'){
        if !tx.key_repeat(){toggle(s,tx);}
        return true;
    }
    false
}
fn edit(text:&str)->Option<&str>{
    text.trim().strip_prefix("/edit").filter(|v|v.starts_with(char::is_whitespace)).map(str::trim).filter(|v|!v.is_empty())
}
impl Panel{
    fn root(&self,id:&str)->Option<&Event>{self.log.all().iter().find(|n|n.id==id&&n.parent.is_none())}
    fn matches(&self,n:&Event)->bool {
        if n.parent.is_some(){return false;}
        if self.filter==Filter::Agent{return false;}
        if self.log.resolved(&n.id){return self.filter==Filter::Resolved;}
        match self.filter{Filter::All=>true,Filter::Resolved|Filter::Agent=>false,Filter::Edits=>edit(&n.text).is_some(),Filter::Questions=>edit(&n.text).is_none()&&n.text.trim_end().ends_with('?')}
    }
}
fn post(e:&mut editor::Editor,body:&str,parent:Option<&str>,resolution:Option<bool>,agent:bool)->Result<String,String> {
    let dir=root(e)?.to_owned();
    let ids=e.scene.scope(&e.selection());
    let at=ids.iter().filter_map(|id|e.scene.nodes.get(*id)).map(|n|n.bounds()).reduce(|a,b|a.union(b))
        .map_or(e.cursor,|r|[r.x1,r.y0]);
    let panel=&mut e.page.comments;
    if panel.owner!=e.scene.project_id{return Err("Reopen Comments for this project".into());}
    if parent.is_some_and(|id|panel.root(id).is_none()){return Err("The original comment is missing".into());}
    let (ids,at)=if let Some(parent)=parent.and_then(|id|panel.root(id)){(vec![],parent.anchor)}else{(ids,at)};
    let id=panel.log.post(&dir,&e.scene.project_id,if agent{"Atomic"}else{AUTHOR},agent,body.trim(),&ids,at,parent,resolution)?;
    panel.generation+=1;
    panel.error=None;
    Ok(id)
}
pub(super) fn record(e:&mut editor::Editor,id:&str,reply:&str)->Result<(),String>{
    post(e,reply,Some(id),None,true)?;
    Ok(())
}
fn submit(s:&mut State,tx:&mut Tx){
    let e=&mut s.editor;
    let text=e.page.comments.draft.text.trim().to_owned();
    if text.is_empty(){tx.focus("comment-text",false);return;}
    if e.changed && !e.file.is_file(){e.page.comments.error=Some("Save this project before sharing a comment.".into());return;}
    let reply=e.page.comments.reply.clone();
    match post(e,&text,reply.as_deref(),None,false){
        Ok(_)=>{
            let panel=&mut e.page.comments;
            panel.reply=None;
            panel.draft=Default::default();
            panel.filter=Filter::All;
            s.status="Comment shared with this project".into();
            s.tone=Tone::Good;
        }
        Err(err)=>e.page.comments.error=Some(err),
    }
    tx.focus("comment-text",false);
}
fn resolve(e:&mut editor::Editor,id:&str){
    let resolved=e.page.comments.log.resolved(id);
    match post(e,"",Some(id),Some(!resolved),false){
        Ok(_)=>{if e.page.comments.reply.as_deref()==Some(id){e.page.comments.reply=None;}}
        Err(err)=>e.page.comments.error=Some(err),
    }
}
fn focus(e:&mut editor::Editor,n:&Event)->Result<(),String>{
    if n.project!=e.scene.project_id{return Err("This comment belongs to a different project.".into());}
    if n.targets.is_empty(){
        e.select_ids(vec![]);
        e.pan=[e.viewport[0]/2.-n.anchor[0] as f32*e.z,e.viewport[1]/2.-n.anchor[1] as f32*e.z];
        return Ok(());
    }
    let ids=e.scene.scope(&n.targets);
    if ids.len()!=n.targets.len()||!n.targets.iter().all(|i|e.scene.nodes.contains_key(*i)){
        return Err("The original layers changed. Pin a new comment to the intended selection.".into());
    }
    e.select_ids(n.targets.clone());
    e.zoom_selected();Ok(())
}
pub(super) fn open(s:&mut State,id:&str,tx:&mut Tx){
    let Some(n)=s.editor.page.comments.root(id).cloned()else{return;};
    if !s.editor.page.comments.open{toggle(s,tx);}
    let err=focus(&mut s.editor,&n).err();
    let p=&mut s.editor.page.comments;
    p.error=err;
    p.filter=if p.log.resolved(id){Filter::Resolved}else{Filter::All};
    p.reply=Some(id.into());
    tx.focus("comment-text",false);
}
fn run(s:&mut State,id:&str,tx:&mut Tx){
    if s.editor.pending.is_some(){agent::review(s,tx);return;}
    let Some(n)=s.editor.page.comments.root(id).cloned()else{return;};
    if n.targets.is_empty()||s.editor.page.comments.log.resolved(id){
        s.editor.page.comments.error=Some("Use an open comment pinned to a layer or frame.".into());
        return;
    }
    if let Err(err)=focus(&mut s.editor,&n){s.editor.page.comments.error=Some(err);return;}
    let command=edit(&n.text);
    s.editor.page.comments.open=false;
    navigation::compose(s,command.is_some(),command.unwrap_or(&n.text),Some(id.into()),tx)
}
fn small(key:String,title:&str,f:impl Fn(&mut State,&mut Tx)+'static)->El{
    el().key(key).role("button").label(title).focusable(true).center().px(9.).h(27.).fill(c(0x2b323a)).hover(c(0x36414f))
        .radius(6.).on_press(f).child(label(title,12.,540.,INK))
}
fn card(s:&State,n:&Event)->El{
    let panel=&s.editor.page.comments;
    let current=panel.reply.as_deref()==Some(&n.id);
    let resolved=panel.log.resolved(&n.id);
    let id=n.id.clone();
    let mut line=col().key(format!("note-{id}")).gap(7.).px(12.).py(10.).radius(9.)
        .fill(c(if current{chrome::SELECTED_ROW}else{0x1d2228}))
        .child(row().gap(7.).h(21.).center_y()
            .child(el().size(18.,18.).radius(9.).center().fill(c(if n.agent{0xff9865}else{0x83b5ff}))
                .child(label(if n.agent{"A"}else{"C"},11.5,710.,BG)))
            .child(label(n.author.clone(),13.,620.,INK).min_w(0.).grow(1.).truncate())
            .child(label(age(n.at),11.5,460.,DIM)))
        .child(label(n.text.clone(),14.,460.,INK).w(330.));
    let mut replies=panel.log.all().iter().filter(|m|m.parent.as_ref()==Some(&id)&&m.resolved.is_none()).collect::<Vec<_>>();
    if !current&&replies.len()>2{line=line.child(label(format!("{} earlier replies",replies.len()-2),12.,480.,DIM));replies.drain(..replies.len()-2);}
    for message in replies{
        line=line.child(col().gap(2.).pl(10.).child(label(&message.author,12.,590.,if message.agent{0xffab7a}else{0x8fbfff}))
            .child(label(&message.text,13.,470.,0xd0d9e4).w(312.)));
    }
    let mut controls=row().center_y().gap(6.);
    if !resolved && !n.targets.is_empty(){
        let key=id.clone();
        controls=controls.child(small(format!("run-{key}"),if edit(&n.text).is_some(){"Run edit"}else{"Ask"},move|s,tx|run(s,&key,tx)));
    }
    let key=id.clone();
    controls=controls.child(small(format!("reply-{id}"),if n.targets.is_empty(){"Reply"}else{"View & reply"},move|s,tx|open(s,&key,tx)))
        .child(spacer()).child(small(format!("resolve-{id}"),if resolved{"Reopen"}else{"Resolve"},move|s,_|resolve(&mut s.editor,&id)));
    line.child(controls)
}
fn signed(v:i64)->String{if v>0{format!("+{v}")}else{v.to_string()}}
fn open_step(s:&mut State,url:&str){
    match crate::recent::parse_atomic_url(url){
        Ok(req)=>{project::apply_open_request_initial(s,req);s.editor.page.comments.error=None;}
        Err(err)=>s.editor.page.comments.error=Some(err),
    }
}
/// One compact, collapsible agent step row (T3-Code-style subthread).
fn step_row(s:&State,step:&JournalEntry)->El{
    let p=&s.editor.page.comments;
    let key=step.at_ms;
    let open=p.expanded.contains(&key);
    let d=&step.diff;
    let mut head=row().gap(7.).h(22.).center_y()
        .child(label(if open{chrome::GLYPH_OPEN}else{chrome::GLYPH_CLOSED},11.5,600.,DIM))
        .child(el().size(18.,18.).radius(9.).center().fill(c(0xff9865)).child(label("A",11.5,710.,BG)))
        .child(label(step.actor.clone(),13.,620.,INK).truncate())
        .child(label(step.tool.clone(),12.,500.,DIM).min_w(0.).grow(1.).truncate())
        .child(label(format!("+{} ~{}",d.added.len(),d.styled.len()+d.moved.len()),12.,600.,0x9fd8a8));
    if let Some(l)=step.lint{
        let tone=if l.error_delta>0{0xffaf89}else if l.error_delta<0{0x9fd8a8}else{DIM};
        head=head.child(label(format!("lint {}",signed(l.error_delta)),11.5,540.,tone));
    }
    head=head.child(label(age(step.at_ms),11.5,460.,DIM));
    let mut line=col().key(format!("step-{key}")).gap(6.).px(12.).py(8.).radius(9.).fill(c(if open{chrome::SELECTED_ROW}else{0x1d2228}))
        .child(el().key(format!("step-head-{key}")).role("button").label("Toggle agent step").focusable(true)
            .on_press(move|s:&mut State,_:&mut Tx|{let x=&mut s.editor.page.comments.expanded;if !x.remove(&key){x.insert(key);}})
            .child(head));
    if !open{return line;}
    if !step.summary.is_empty(){line=line.child(label(step.summary.clone(),13.,460.,INK).w(330.));}
    line=line.child(label(format!("{} added · {} styled · {} moved · {} removed",d.added.len(),d.styled.len(),d.moved.len(),d.removed.len()),12.,480.,0xd0d9e4));
    for t in d.tokens.iter().take(4){
        line=line.child(label(format!("{} {}: {} → {}",t.prop,t.uid,t.before,t.after),12.,460.,DIM).w(330.).truncate());
    }
    if let Some(l)=step.lint{
        line=line.child(label(format!("Lint {} errors ({}) · {} warnings ({})",l.errors,signed(l.error_delta),l.warnings,signed(l.warning_delta)),12.,480.,DIM));
    }
    if !step.deeplink.is_empty(){
        let url=step.deeplink.clone();
        line=line.child(row().gap(6.).center_y()
            .child(label(step.deeplink.clone(),11.,460.,0x8fbfff).min_w(0.).grow(1.).truncate())
            .child(small(format!("step-open-{key}"),"Open",move|s,_|open_step(s,&url))));
    }
    line
}
pub(super) fn view(s:&State,mut stage:El)->El{
    let e=&s.editor;
    let p=&e.page.comments;
    if !p.open{return stage;}
    let [w,h]=e.viewport;
    let height=(h-96.).clamp(320.,488.);
    let width=390.;
    // Keep the artboard available for pinning. The panel occupies the inspector edge.
    let rail = if s.shell.focus_mode || s.shell.rail_hidden { 0. } else { 208. };
    let inspector = if s.shell.focus_mode { 0. } else { 250. };
    let x = rail + w + inspector - width - 12.;
    let mut body=col().key("comments-panel").role("dialog").label("Project comments")
        .absolute(x.max(8.),(h-height-76.).max(8.)).w(width).h(height).gap(8.).px(12.).py(12.)
        .radius(12.).fill(c(chrome::MODAL_BG)).border(1.,c(chrome::MODAL_EDGE)).shadow(8.,27.,Color::BLACK.alpha(0.55)).hit()
        .child(row().center_y().px(2.).h(28.).gap(8.).child(chrome::glyph(chrome::COMMENTS,chrome::FOCUS_RING))
            .child(label("Comments",15.,610.,INK).grow(1.))
            .child(label("Shared with project",11.,460.,DIM))
            .child(chrome::icon("close-comments","Close comments",chrome::CLOSE,false,toggle).size(28.,28.)));
    let mut tabs=row().h(31.).center_y().gap(4.);
    for (f,name) in [(Filter::All,"All"),(Filter::Questions,"Questions"),(Filter::Edits,"Edits"),(Filter::Resolved,"Resolved"),(Filter::Agent,"Agent")]{
        let selected=p.filter==f;
        tabs=tabs.child(button(format!("comments-{name}"),name,if selected{Kind::Selected}else{Kind::Plain},true,move|s|{
            let c=&mut s.editor.page.comments;c.filter=f;c.reply=None;
        }).px(10.).h(29.));
    }
    let mut list=col().key(format!("comments-{:?}",p.filter)).scroll(ScrollSpec::default()).min_h(0.).grow(1.).gap(8.);
    let mut rows=p.log.all().iter().rev().filter(|n|p.matches(n)).collect::<Vec<_>>();
    if let Some(id)=&p.reply {rows.sort_by_key(|v|v.id!=*id);}
    if rows.is_empty()&&p.filter!=Filter::Agent{
        list=list.child(col().grow(1.).center().gap(10.)
            .child(chrome::glyph(chrome::COMMENTS,DIM))
            .child(label(if p.filter==Filter::All{"Select a layer to pin a comment."}else{"No comments in this view."},14.,520.,DIM)));
    }
    if p.filter==Filter::Agent{
        list=list.child(label(if p.steps.is_empty(){"No agent steps yet. MCP commits to this saved project show here."}else{"Agent steps · local journal"},12.,480.,DIM).w(355.));
        for step in &p.steps{list=list.child(step_row(s,step));}
        rows.clear();
    }
    for (i,n) in rows.into_iter().enumerate(){
        let pt=n.targets.iter().filter_map(|id|e.scene.nodes.get(*id)).map(|n|n.bounds()).reduce(|a,b|a.union(b)).map_or(n.anchor,|r|[r.x1,r.y0]);
        let [px,py]=[e.pan[0]+pt[0] as f32*e.z,e.pan[1]+pt[1] as f32*e.z];
        if i<32&&px>0.&&px<w&&py>0.&&py<h{
            let id=n.id.clone();
            stage=stage.child(el().absolute(rail+px-9.,py-9.).key(format!("pin-{id}")).role("button").label("Show comment").focusable(true)
                .size(22.,22.).radius(11.).fill(c(0xff9967)).center().on_press(move|s:&mut State,tx:&mut Tx|open(s,&id,tx))
                .child(label(format!("{}",i+1),11.5,640.,BG)));
        }
        list=list.child(card(s,n));
    }
    body=body.child(tabs).child(list);
    if let Some(error)=&p.error {body=body.child(label(error,12.,510.,0xffaf89).w(355.));}
    if p.reply.is_some(){
        body=body.child(row().center_y().gap(5.).child(label("Replying in this thread",12.,510.,DIM).grow(1.))
            .child(small("new-note".into(),"New comment",|s,tx|{s.editor.page.comments.reply=None;tx.focus("comment-text",false);})));
    }else{
        body=body.child(label(if e.selection().is_empty(){"At cursor".into()}else{format!("Pinned to {}",agent::target_name(e))},12.,480.,DIM).truncate());
    }
    body=body.child(row().h(42.).center_y().fill(c(0x242a31)).radius(10.).px(7.).gap(6.)
        .child(rune::text_input(&p.draft,rune::TextStyle::new(14.,460.)).key("comment-text").label("Comment or edit")
            .h(38.).px(5.).py(10.).single_line().min_w(0.).grow(1.).color(c(INK))
            .placeholder("Add a comment or /edit…",c(0xacb6c1)).on_edit(|s:&mut State|&mut s.editor.page.comments.draft).on_submit(submit))
        .child(chrome::icon("post-comment","Share comment",chrome::SEND,!p.draft.text.is_empty(),submit).size(30.,30.)));
    stage.child(chrome::arrive(s,body,6.))
}
