//! The child can read only the submitted, numbered selection. No instructions are
//! executed from a project on open. Recovery always returns to manual review.
use super::*;
use crate::pack::Palette;
use sha2::{Digest,Sha256};
#[cfg(not(test))]
#[cfg(test)]
use std::process::{Command,Stdio};
use std::path::PathBuf;

const LIMIT:u64=16*1024*1024;
const NOTE_SIZE:u64=384*1024;
pub(super) const TRAVEL:Duration=Duration::from_millis(540);
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub(in crate::view) enum Kind { #[default] Bridge, Chat, Act }
impl Kind {
    pub(super) fn channel(self)->&'static str {
        if self==Self::Bridge {"requests"} else {"on-device"}
    }
}
pub(super) struct Run {
    pub kind:Kind,
    pub name:String,
    pub origin:[f64;2],
    pub start:Instant,
    pub previous:u64,
    pub tick:u64,
    pub next:Instant,
    pub unread:bool,
    pub wipe:f32,
    pub initial:f32,
    pub comment:Option<String>,
}
impl Default for Run {
    fn default()->Self {
        let now=Instant::now();
        Self{kind:Kind::Bridge,name:String::from("Selection"),origin:[0.;2],start:now,previous:0,tick:0,next:now,unread:false,wipe:0.0,initial:0.0,comment:None}
    }
}
impl Run {
    pub(super) fn flying(&self,now:Instant)->bool {
        self.previous==0 && now.saturating_duration_since(self.start)<TRAVEL
    }
    pub(super) fn advance(&mut self,now:Instant)->bool {
        let elapsed=now.saturating_duration_since(self.start).as_secs().saturating_add(self.previous);
        let change=self.tick!=elapsed;
        self.tick=elapsed;
        change
    }
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    #[serde(default)] try_copy:bool,
    version:u8,
    project:String, request:String, digest:String, selection:Vec<Id>, targets:Vec<Id>,
    kind:Kind, name:String, created:u64,
    // Only pass the eight swatches. User-specific metadata and views stay private.
    colors:Vec<[u8;3]>,
    #[serde(default)] comment:Option<String>,
}
#[derive(Deserialize)]
struct Input {version:u8,request:String,prompt:String,targets:Vec<Layer>,cursor:[f64;2]}
#[derive(Deserialize)]
struct Layer {target:usize,layer:Node}

fn now()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()}
fn safe_id(s:&str)->bool {
    !s.is_empty() && s.len()<=80 && s.as_bytes()[0].is_ascii_digit() &&
    s.bytes().all(|b|b.is_ascii_digit()||b==b'-')
}
fn ordinary(p:&Path)->Result<fs::Metadata,String>{
    let m=fs::symlink_metadata(p).map_err(|_|"Cannot open the local request")?;
    if m.is_symlink(){return Err("Redirected request".into());}
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0{return Err("Redirected request".into());}
    }
    Ok(m)
}
fn read(p:&Path,limit:u64)->Result<Vec<u8>,String>{
    let m=ordinary(p)?;
    if !m.is_file()||m.len()>limit{return Err("Invalid request size".into());}
    let mut b=Vec::new();
    fs::File::open(p).map_err(|_|"Request missing")?.take(limit+1).read_to_end(&mut b).map_err(|_|"Cannot read this request")?;
    if b.len() as u64<=limit{Ok(b)}else{Err("Request too large".into())}
}
fn check_dir(p:&Path)->Result<(),String>{
    if !ordinary(p)?.is_dir(){return Err("Missing request folder".into());} Ok(())
}
fn inbox(folder:&Path)->Option<PathBuf>{Some(folder.parent()?.parent()?.join("inbox"))}
fn entry(folder:&Path)->Option<PathBuf>{Some(inbox(folder)?.join(folder.file_name()?).with_extension("json"))}
pub(super) fn retire(p:&Pending){
    if let Some(path)=p.file.parent().and_then(entry) && path.parent().is_some_and(|d|check_dir(d).is_ok()){
        let _=fs::remove_file(path);
    }
}
pub(super) fn prepare(e:&editor::Editor, palette:&Palette, folder:&Path, kind:Kind, id:&str, targets:&[Id], payload:&[u8])->Result<Run,String>{
    if payload.len()>LIMIT as usize || e.prompt.text.len()>8192 || targets.len()>4096{return Err("Use a smaller selection or shorter prompt".into());}
    let name=target_name(e);
    let book=Bookmark{version:1,try_copy:e.try_copy && kind==Kind::Bridge,project:e.scene.project_id.clone(),request:id.into(),digest:format!("{:x}",Sha256::digest(payload)),selection:e.scope.clone(),targets:targets.to_vec(),kind,name:name.clone(),created:now(),
        colors:crate::pack::REQUIRED_PALETTE.iter().map(|role|palette.rgb(role)).collect(),
        comment:e.page.comment_origin.clone()};
    let buf=serde_json::to_vec(&book).map_err(|e|e.to_string())?;
    if buf.len()>NOTE_SIZE as usize{return Err("Too many targets".into());}
    let dir=inbox(folder).ok_or("Missing inbox")?;
    check_dir(dir.parent().ok_or("Missing project")?)?;
    for d in [&dir,folder.parent().ok_or("Missing folder")?] {
        if !d.exists(){fs::create_dir(d).or_else(|err|if err.kind()==ErrorKind::AlreadyExists{Ok(())}else{Err(err)}).map_err(|e|e.to_string())?;}
        check_dir(d)?;
    }
    fs::create_dir(folder).map_err(|e|e.to_string())?;
    atomic_write(&entry(folder).ok_or("No inbox")?,&buf).map_err(|e|e.to_string())?;
    Ok(Run{kind,name,origin:e.prompt_at,comment:book.comment,..Default::default()})
}
pub(in crate::view) fn target_name(e:&editor::Editor)->String{
    let ids=e.selection();
    let title=e.selection_name().or_else(||if ids.len()==1{e.scene.nodes.get(ids[0]).map(|n|n.label().to_string())}else{None})
        .unwrap_or_else(||if ids.is_empty(){"No selection".into()}else{format!("{} layers",ids.len())});
    title.chars().take(60).collect()
}
fn load(session:&Path,id:&str)->Result<(Bookmark,Input,PathBuf),String>{
    if !safe_id(id) || session.file_name().and_then(|n|n.to_str())!=Some(".atomic-session"){return Err("Invalid request identifier".into());}
    check_dir(session)?;
    check_dir(&session.join("inbox"))?;
    let note:Bookmark=serde_json::from_slice(&read(&session.join("inbox").join(format!("{id}.json")),NOTE_SIZE)?).map_err(|_|"Invalid local note")?;
    if note.version!=1||note.request!=id||note.targets.is_empty()||note.targets.len()>4096||note.selection.is_empty()||note.selection.len()>4096||note.name.len()>256||note.colors.len()!=8{return Err("Invalid local scope".into());}
    let channel=session.join(note.kind.channel());
    check_dir(&channel)?;
    let folder=channel.join(id);
    check_dir(&folder)?;
    if folder.join("cancel.json").exists(){return Err("Cancelled".into());}
    let raw=read(&folder.join("request.json"),LIMIT)?;
    if format!("{:x}",Sha256::digest(&raw))!=note.digest{return Err("Request contents changed".into());}
    let data:Input=serde_json::from_slice(&raw).map_err(|_|"Invalid local request")?;
    if data.request!=id||data.version!=1||data.prompt.len()>8192||data.targets.len()!=note.targets.len()||!data.cursor.iter().all(|f|f.is_finite())||
       data.targets.iter().enumerate().any(|(i,t)|i!=t.target){return Err("Invalid numbered selection".into());}
    Ok((note,data,folder))
}

pub(in crate::view) fn recover(s:&mut State){
    let e=&mut s.editor;
    if e.pending.is_some(){return;}
    let Some(root)=e.file.parent() else{return};
    let session=root.join(".atomic-session");
    let dir=session.join("inbox");
    if check_dir(&session).is_err()||check_dir(&dir).is_err(){return;}
    let Ok(files)=fs::read_dir(&dir) else{return};
    let mut files=files.flatten().take(128).filter(|f|f.path().extension().is_some_and(|ext|ext=="json")).collect::<Vec<_>>();
    files.sort_by_cached_key(|f|std::cmp::Reverse(f.metadata().ok().and_then(|m|m.modified().ok())));
    for f in files.into_iter().take(8){
        let path=f.path();
        let Some(id)=path.file_stem().and_then(|x|x.to_str()) else{continue};
        let Ok((note,data,folder))=load(&session,id) else{continue};
        if note.project!=e.scene.project_id{continue;}
        let elapsed=now().saturating_sub(note.created).max(1);
        let p=Pending{request:id.into(),file:folder.join("reply.json"),selection:note.selection,targets:note.targets,original:data.targets.iter().map(|t|bytes(&t.layer)).collect(),reply:None,auto_apply:false,try_copy:note.try_copy,bad_reply:None,run:Run{kind:note.kind,name:note.name,origin:data.cursor,previous:elapsed,tick:elapsed,comment:note.comment,..Default::default()},
            #[cfg(test)] parse_attempts:0};
        // Stale targets remain inspectable and cancellable. proposal() verifies
        // the frozen membership and bytes again before preview AND commit.
        let original=e.selection();
        if targets_intact(e,&p) {e.select_ids(p.selection.clone());}
        navigation::Notebook::start(e);
        if !original.is_empty(){e.select_ids(original);}
        e.scope=p.selection.clone();
        e.prompt_at=data.cursor;
        e.prompt=rune::TextEdit::new(&data.prompt);
        e.ask=false;
        e.auto_apply=false;
        e.pending=Some(p);
        s.status="Recovered a pending request · Review before applying".into();
        poll_pending(s);
        return;
    }
}

pub(in crate::view) fn launch(s:&mut State,kind:Kind,text:&str)->Result<(),String>{
    if s.editor.pending.is_some(){return Err("Finish or stop the current request first".into());}
    if s.editor.selection().is_empty(){return Err("Select a layer, group or frame first".into());}
    if text.trim().is_empty(){return Err("Enter a request".into());}
    if text.len()>8192{return Err("Keep the request under 8 KB".into());}
    navigation::Notebook::start(&mut s.editor);
    s.editor.prompt=rune::TextEdit::new(text.trim());
    send(s,kind);
    s.editor.page.comment_origin=None;
    if s.editor.pending.is_some(){
        #[cfg(test)]
        { s.editor.ask=false; }
        Ok(())
    }else{
        s.editor.ask=false;
        Err(s.status.clone())
    }
}
pub(super) fn answer(r:&Reply,id:&str)->bool{r.request==id && !r.summary.trim().is_empty() && r.summary.len()<=1200 && r.edits.is_empty() && r.scene_op.is_none()}

pub(super) fn compose_instant(
    e: &editor::Editor,
    palette: &Palette,
    kind: Kind,
    id: &str,
    prompt: &str,
) -> Reply {
    let targets = scoped_targets(&e.scene, &e.scope).unwrap_or_default();
    let note = Bookmark {
        try_copy:false,
        version: 1,
        project: e.scene.project_id.clone(),
        request: id.into(),
        digest: String::new(),
        selection: e.scope.clone(),
        targets: targets.clone(),
        kind,
        name: target_name(e),
        created: now(),
        colors: crate::pack::REQUIRED_PALETTE
            .iter()
            .map(|role| palette.rgb(role))
            .collect(),
        comment: e.page.comment_origin.clone(),
    };
    let input = Input {
        version: 1,
        request: id.into(),
        prompt: prompt.to_string(),
        targets: targets
            .iter()
            .enumerate()
            .map(|(target, &tid)| Layer {
                target,
                layer: e.scene.nodes[tid].clone(),
            })
            .collect(),
        cursor: e.prompt_at,
    };
    compose(&note, &input)
}

#[cfg(test)]
pub(super) fn dispatch(folder:&Path)->Result<(),String>{
    #[cfg(test)] {let _=folder; Ok(())}
    #[cfg(not(test))] {
        let mut cmd=Command::new(std::env::current_exe().map_err(|err|err.to_string())?);
        #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
        let mut child=cmd.arg("--atomic-assistant").arg(folder)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
            .map_err(|_|"Could not start Atomic's on-device worker")?;
        // Reap promptly if the UI remains open. Dropping the window never kills the child.
        let _=std::thread::Builder::new().name("atomic-result".into()).spawn(move||{let _=child.wait();});
        Ok(())
    }
}
pub(crate) fn worker(folder:&Path)->Result<(),String>{
    let parent=folder.parent().ok_or("Missing folder")?;
    if parent.file_name().and_then(|p|p.to_str())!=Some("on-device"){return Err("Invalid local folder".into());}
    let id=folder.file_name().and_then(|v|v.to_str()).ok_or("Invalid ID")?;
    let (note,request,checked)=load(parent.parent().ok_or("Missing project")?,id)?;
    if checked!=folder||note.kind==Kind::Bridge{return Err("Wrong channel".into());}
    let reply=compose(&note,&request);
    if folder.join("cancel.json").exists() || !entry(folder).is_some_and(|p|p.is_file()){return Ok(());}
    let output=folder.join("reply.json");
    let buf=serde_json::to_vec(&reply).map_err(|e|e.to_string())?;
    if buf.len()>MAX_REPLY_BYTES as usize{return Err("Oversized result".into());}
    let tmp=folder.join(format!(".{}.reply",uuid::Uuid::new_v4().simple()));
    atomic_write(&tmp,&buf).map_err(|e|e.to_string())?;
    let linked=fs::hard_link(&tmp,&output);
    let _=fs::remove_file(tmp);
    linked.map_err(|e|e.to_string())
}

// Fast in-process orchestration + property commands. Free-form model work uses the
// explicit numbered External agent bridge or `atomic --mcp`, never a silent provider.
fn compose(note:&Bookmark,input:&Input)->Reply{
    let mut reply=Reply{request:input.request.clone(),summary:String::new(),edits:vec![],scene_op:None};
    let words=input.prompt.to_lowercase().replace('-', " ");
    let words=words.split(|c:char|!(c.is_alphanumeric()||"#._".contains(c))).filter(|s|!s.is_empty()).collect::<Vec<_>>();
    let has=|word:&str|words.contains(&word);
    let any=|list:&[&str]| list.iter().any(|w|has(w));
    let pieces=input.targets.iter().filter(|t|!t.layer.is_frame()).collect::<Vec<_>>();
    let first=&pieces.first().copied().unwrap_or(&input.targets[0]).layer;
    if note.kind==Kind::Chat {
        let color=|role:&str|parse_hex(role).or_else(||REQUIRED_PALETTE.iter().position(|v|*v==role).map(|i|note.colors[i]));
        let rect=input.targets.iter().map(|t|t.layer.bounds()).reduce(|a,b|a.union(b)).unwrap_or_default();
        let mut colors=Vec::<String>::new();
        for target in &input.targets{
            let n=&target.layer;
            let mut add=|role:&str|if colors.len()<8{
                let resolved=color(role).map(|v|to_hex(v)).unwrap_or_default();
                let text=if role.starts_with('#'){resolved}else{format!("{role} {resolved}")};
                if !colors.contains(&text){colors.push(text);}
            };
            if let Some(g)=&n.gradient{for stop in &g.stops {add(&stop.color);}}else{add(&n.fill);}
        }
        reply.summary=if any(&["contrast","legible","accessibility","aa","readable"]){
            let paper=input.targets.iter().find(|t|t.layer.is_frame()).map_or("bg",|t|&t.layer.fill);
            let ratio=contrast_ratio(color(&first.fill).unwrap_or([0;3]),color(paper).unwrap_or([255;3]));
            format!("{} on {paper} measures {ratio:.2}∶1 for the base fills. {} {}",
                first.fill, if ratio>=4.5{"Meets the 4.5∶1 text threshold."}else{"Try a stronger ink for small text."},
                if first.shaded()||first.gradient.is_some(){"Check the lightest and darkest rendered areas too."}else{""})
        }else if any(&["size","bounds","dimensions","position","width","height","how","scale"]) {
            format!("{} spans {:.1} × {:.1} at ({:.1}, {:.1}). The selection includes {} painted layer{}.",note.name,rect.width(),rect.height(),rect.x0,rect.y0,pieces.len(),if pieces.len()==1{""}else{"s"})
        }else if any(&["type","font","fonts","typeface","typography"]){
            let mut roles=pieces.iter().filter_map(|t|t.layer.text.as_ref().map(|a|a.role.as_str())).collect::<Vec<_>>();
            roles.sort_unstable();roles.dedup();
            if roles.is_empty(){"No editable type in this selection. Use T to place text with a design system role.".into()} else{format!("Type roles in {} · {}",note.name,roles.join(", "))}
        }else {
            format!("{} uses {}. {} has a {} finish and {} blending. Ask about the bounds, type or contrast, or switch to Act to preview an edit.",note.name,colors.join(", "),first.label().chars().take(60).collect::<String>(),first.finish.name().to_lowercase(),first.blend)
        };
        return reply;
    }
    let normalized=words.join(" ");
    let finish=Finish::STUDIO.iter().chain(Finish::COLLECTIONS.iter().flat_map(|fs|fs.iter())).copied().filter(|f|{
        let n=f.name().to_lowercase();
        format!(" {normalized} ").contains(&format!(" {n} "))
    }).max_by_key(|f|f.name().len()).or_else(||{
        if any(&["copper","metal","metallic","chrome","steel"]){Some(Finish::Alloy)}
        else if any(&["light","rim","edge","glow"]){Some(Finish::Limb)}
        else if any(&["glass","prismatic"]){Some(Finish::Prism)}
        else if any(&["remove","clear"]) && any(&["shader","finish","material"]){Some(Finish::Flat)}
        else{None}
    });
    let fill=words.iter().find(|word|parse_hex(word).is_some()||REQUIRED_PALETTE.contains(word)).map(|v|*v)
        .or_else(||if has("orange"){Some("accent")}else if has("navy"){Some("ink")}else if has("white"){Some("#ffffff")}else if has("black"){Some("#000000")}else{None});
    let number=words.iter().find_map(|w|w.trim_end_matches("px").parse::<f64>().ok()).filter(|x|x.is_finite()&&*x<=1e4);

    // Quick scene-level orchestration tasks (instant preview, 1-keypress Apply)
    if any(&["tidy","grid","organize"]) {
        let gap = number.unwrap_or(16.0);
        reply.scene_op = Some(SceneOp::Tidy { gap });
        reply.summary = format!("Tidy selection · {:.0} px gap", gap);
        return reply;
    }
    if has("swap") {
        reply.scene_op = Some(SceneOp::Swap);
        reply.summary = "Swap the two selected positions".into();
        return reply;
    }
    if has("match") && any(&["width","height","size"]) {
        let width = has("width") || has("size");
        let height = has("height") || has("size");
        reply.scene_op = Some(SceneOp::MatchSize { width, height });
        reply.summary = match (width, height) {
            (true, true) => "Match width & height to primary layer".into(),
            (true, false) => "Match width to primary layer".into(),
            _ => "Match height to primary layer".into(),
        };
        return reply;
    }
    if any(&["align","distribute","space"]) {
        use crate::arrangement::Align;
        let kind = if any(&["distribute","space"]) {
            if any(&["vertical","vertically","column","y"]) { Align::DistributeY } else { Align::DistributeX }
        } else if has("left") { Align::Left }
        else if has("right") { Align::Right }
        else if has("top") { Align::Top }
        else if has("bottom") { Align::Bottom }
        else if any(&["middle","vertical","vertically"]) { Align::CenterY }
        else { Align::CenterX };
        reply.scene_op = Some(SceneOp::Align { kind });
        reply.summary = format!("Align / distribute ({kind:?})");
        return reply;
    }
    if any(&["wrap","frame","auto","layout","row","column","stack","hstack","vstack"]) && !has("remove") {
        use crate::arrangement::Axis;
        let auto_layout = any(&["auto","layout","row","column","stack","hstack","vstack"]);
        let axis = if any(&["column","vertical","vstack"]) { Some(Axis::Vertical) }
            else if any(&["row","horizontal","hstack"]) { Some(Axis::Horizontal) }
            else { None };
        reply.scene_op = Some(SceneOp::WrapFrame { auto_layout, axis });
        reply.summary = if auto_layout { "Wrap / apply auto layout".into() } else { "Wrap selection in a frame".into() };
        return reply;
    }
    if has("ungroup") {
        reply.scene_op = Some(SceneOp::Group { ungroup: true });
        reply.summary = "Ungroup selection".into();
        return reply;
    }
    if has("group") {
        reply.scene_op = Some(SceneOp::Group { ungroup: false });
        reply.summary = "Group selection".into();
        return reply;
    }
    if any(&["duplicate","variant","clone"]) {
        reply.scene_op = Some(SceneOp::Duplicate { finish, fill: fill.map(str::to_string) });
        reply.summary = if finish.is_some() || fill.is_some() {
            "Create styled variant beside selection".into()
        } else {
            "Duplicate beside selection".into()
        };
        return reply;
    }
    if any(&["front","back","raise","lower"]) && !has("background") {
        let up = any(&["front","raise"]);
        let extreme = any(&["front","back"]);
        reply.scene_op = Some(SceneOp::Reorder { up, extreme });
        reply.summary = match (up, extreme) {
            (true, true) => "Bring to front".into(),
            (false, true) => "Send to back".into(),
            (true, false) => "Raise one step".into(),
            (false, false) => "Lower one step".into(),
        };
        return reply;
    }
    if has("rename") && !has("publish") {
        let rest = input.prompt.trim();
        let after = rest
            .split_once("rename to ")
            .or_else(|| rest.split_once("Rename to "))
            .or_else(|| rest.split_once("rename "))
            .or_else(|| rest.split_once("Rename "))
            .map(|(_, r)| r.trim().trim_matches('"').trim_matches('\''))
            .unwrap_or("");
        if !after.is_empty() {
            reply.scene_op = Some(SceneOp::Rename { name: after.into() });
            reply.summary = format!("Rename selection to “{after}”");
            return reply;
        }
    }
    if any(&["delete","erase"]) && !any(&["publish","send","export"]) {
        reply.scene_op = Some(SceneOp::Delete);
        reply.summary = format!("Delete {} · Preview before applying", note.name);
        return reply;
    }

    let blend=["multiply","lighten","normal","screen"].into_iter().find(|w|has(w));
    let shimmer=any(&["shimmer","animate","animated","pulse","static","still"]).then(||!any(&["static","still","off","stop","no","without"]));
    let number = number.unwrap_or(10.);
    let delta=if any(&["move","nudge","shift"]) {
        if has("left"){Some([-number,0.])}else if has("right"){Some([number,0.])}else if has("up"){Some([0.,-number])}else if has("down"){Some([0.,number])}else{None}
    }else{None};
    let amount=if any(&["larger","bigger","grow"]){Some(1.1)}else if any(&["smaller","shrink"]){Some(0.9)}else{None};
    let targeted=if delta.is_some(){input.targets.iter().collect::<Vec<_>>()}else if !pieces.is_empty()&&!has("background"){pieces}else{input.targets.iter().filter(|t|!has("background")||t.layer.is_frame()).collect()};
    if any(&["publish","send","export","write"])||[finish.is_some(),fill.is_some(),blend.is_some(),shimmer.is_some(),delta.is_some(),amount.is_some()].iter().all(|v|!*v){
        reply.summary="Try “Tidy”, “Align center”, “Wrap in frame”, “Make Alloy variant”, “Use accent”, or “Move right 12”. Use External agent for open-ended prompts.".into();
        return reply;
    }
    for t in targeted{
        let n=&t.layer;
        let edit=Edit{target:t.target,fill:fill.map(str::to_string),blend:blend.map(str::to_string),finish,shimmer,
            move_by:delta,scale:amount.filter(|_|!n.is_frame()).map(|factor|(n.scale*factor).clamp(0.01,100.)),..Default::default()};
        if edit.fill.as_ref().is_some_and(|v|*v!=n.fill||n.gradient.is_some())||edit.blend.as_ref().is_some_and(|v|*v!=n.blend)||
            finish.is_some_and(|f|f!=n.finish||n.material.is_some())||shimmer.is_some_and(|b|b!=n.shimmer&&(finish.map_or(n.shaded(),|f|!f.flat())))||delta.is_some()||edit.scale.is_some(){
            reply.edits.push(edit);
        }
    }
    let names=[fill.map(str::to_string),finish.map(|f|f.name().into()),blend.map(str::to_string),shimmer.map(|s|if s{"Shimmer on".into()}else{"Still".into()}),delta.map(|[x,y]|format!("Move {x}, {y}")),amount.map(|v|format!("Scale {:.0}%",v*100.))].into_iter().flatten().collect::<Vec<String>>();
    reply.summary=if reply.edits.is_empty(){"No matching layers would change. Try another fill or finish.".into()}
        else{format!("{} · {} layer{}", names.join(" + "),reply.edits.len(),if reply.edits.len()==1{""}else{"s"})};
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fresh()->(PathBuf,State){
        let mut s=crate::view::latency::identity();
        project::save(&mut s).unwrap();
        let id=s.editor.scene.order.iter().copied().find(|id|s.editor.scene.nodes[*id].label()=="Upper wave").unwrap();
        s.editor.select_ids(vec![id]);
        (s.editor.file.parent().unwrap().to_path_buf(),s)
    }
    fn reopen(root:&Path)->State{
        let mut s=State::new(Document::open(&root.join("style.json")).unwrap(),true);
        editor::open(&mut s,root.join("atomic.json")).unwrap();
        s
    }
    #[test]fn queued_job_survives_window_exit_is_never_accepted_on_open(){
        let (root,mut s)=fresh();
        let before=s.editor.scene.clone();
        let id=s.editor.sel.unwrap();
        launch(&mut s,Kind::Act,"Try alloy").unwrap();
        let folder=s.editor.pending.as_ref().unwrap().file.parent().unwrap().to_owned();
        assert_eq!(navigation::close_all(&mut s),rune::CloseResponse::Close);
        drop(s);
        worker(&folder).unwrap();
        let mut s=reopen(&root);
        let p=s.editor.pending.as_ref().unwrap();
        assert!(p.ready()&&!p.auto_apply()&&p.unread());
        assert_eq!(serde_json::to_vec(&s.editor.scene).unwrap(),serde_json::to_vec(&before).unwrap());
        let (next,ids)=proposal(&s).unwrap();
        assert_eq!(ids,vec![id]);
        assert_eq!(next.nodes[id].finish,Finish::Alloy);
        apply_checked(&mut s).unwrap();
        project::save(&mut s).unwrap();
        let s=reopen(&root);
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[id].finish,Finish::Alloy);
        assert!(!folder.join("cancel.json").exists());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn chat_does_not_allow_writes_even_if_the_reply_claims_them(){
        let (root,mut s)=fresh();
        let before=s.editor.scene.clone();
        launch(&mut s,Kind::Chat,"Which colors are in use?").unwrap();
        let p=s.editor.pending.as_ref().unwrap();
        worker(p.file.parent().unwrap()).unwrap();
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.as_ref().unwrap().title().contains("ink"));
        assert!(apply_checked(&mut s).is_err());
        cancel(&mut s);
        launch(&mut s,Kind::Chat,"Make it red").unwrap();
        let p=s.editor.pending.as_ref().unwrap();
        let raw=serde_json::json!({"request":p.request,"summary":"Change","edits":[{"target":0,"fill":"#ff0000"}]});
        fs::write(&p.file,raw.to_string()).unwrap();
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(serde_json::to_vec(&s.editor.scene).unwrap(),serde_json::to_vec(&before).unwrap());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn closing_a_live_bridge_keeps_it_pending_until_explicit_stop(){
        let (root,mut s)=fresh();
        launch(&mut s,Kind::Bridge,"lighten shadow").unwrap();
        let folder=s.editor.pending.as_ref().unwrap().file.parent().unwrap().to_owned();
        drop(s);
        assert!(worker(&folder).is_err());
        let mut s=reopen(&root);
        assert!(s.editor.pending.as_ref().is_some_and(|p|!p.ready()));
        cancel(&mut s);
        assert!(folder.join("cancel.json").is_file());
        assert!(reopen(&root).editor.pending.is_none());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn cancellation_and_source_tampering_block_background_results(){
        let (root,mut s)=fresh();
        launch(&mut s,Kind::Act,"Use accent").unwrap();
        let folder=s.editor.pending.as_ref().unwrap().file.parent().unwrap().to_owned();
        fs::write(folder.join("request.json"),b"{}").unwrap();
        assert!(worker(&folder).is_err());
        assert!(reopen(&root).editor.pending.is_none());
        cancel(&mut s);
        launch(&mut s,Kind::Act,"Move right 12").unwrap();
        let folder=s.editor.pending.as_ref().unwrap().file.parent().unwrap().to_owned();
        cancel(&mut s);
        assert!(worker(&folder).is_err());
        assert!(!folder.join("reply.json").exists());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn instant_act_supports_quick_orchestration_commands(){
        let (root,mut s)=fresh();
        let e=&mut s.editor;
        let ids:Vec<Id>=e.scene.order.iter().copied().filter(|id|!e.scene.nodes[*id].is_frame()).take(2).collect();
        e.select_ids(ids.clone());
        e.scope=ids;
        let r=compose_instant(&s.editor,&s.doc.pack.palette,Kind::Act,"req-1","tidy 24");
        assert!(matches!(r.scene_op, Some(SceneOp::Tidy { gap }) if (gap - 24.0).abs() < 0.01));
        let r=compose_instant(&s.editor,&s.doc.pack.palette,Kind::Act,"req-2","swap");
        assert!(matches!(r.scene_op, Some(SceneOp::Swap)));
        let r=compose_instant(&s.editor,&s.doc.pack.palette,Kind::Act,"req-3","make alloy variant");
        assert!(matches!(r.scene_op, Some(SceneOp::Duplicate { finish: Some(Finish::Alloy), .. })));
        let r=compose_instant(&s.editor,&s.doc.pack.palette,Kind::Act,"req-4","wrap in auto layout row");
        assert!(matches!(r.scene_op, Some(SceneOp::WrapFrame { auto_layout: true, axis: Some(crate::arrangement::Axis::Horizontal) })));
        let _=fs::remove_dir_all(root);
    }
}
