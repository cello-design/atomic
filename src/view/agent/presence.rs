//! The cursor travels once. Rebuilds after arrival are driven by replies and the clock.
use super::*;
const ORANGE:u32=0xff8153;
pub(in crate::view) fn review(s:&mut State,tx:&mut Tx) {
    if s.editor.pending.is_none() || s.editor.interacting(){return;}
    if s.editor.tab!=workspace::Tab::Design {workspace::switch(s,workspace::Tab::Design);}
    s.shell.settings=false;
    s.shell.popup=None;
    let e=&mut s.editor;
    if let Some(p)=e.pending.as_mut(){p.mark_read();}
    e.ask=true;
    e.page.comments.open=false;
    tx.blur();
    tx.instant();
}
pub(in crate::view) fn acknowledge(s:&mut State){
    let e=&mut s.editor;
    let Some(p)=e.pending.take() else{return};
    if !p.response_only() {e.pending=Some(p);return;}
    navigation::Notebook::finish(e,&p.title());
    jobs::retire(&p);
    e.ask=false;
    e.prompt=rune::TextEdit::default();
    s.status="Answer saved to Threads".into();
    s.tone=Tone::Good;
}
fn panel(s:&State,p:&Pending,error:Option<&str>)->El{
    let e=&s.editor;
    let w=464f32.min((e.viewport[0]-24.).max(280.));
    let left=((e.viewport[0]-w)*0.5).max(8.);
    let chat=p.response_only();
    let active=p.ready();
    let text=if !active{"Waiting for a reply".into()}else{p.title()};
    let mut actions=row().h(32.).center_y().gap(6.);
    if !active {
        actions=actions.child(button("stop-request","Stop",Kind::Plain,true,cancel));
    }else if chat{
        if p.run.comment.is_some(){
            actions=actions.child(button("share-answer","Reply in Comments",Kind::Plain,true,|s|{
                let Some((id,title))=s.editor.pending.as_ref().and_then(|p|p.run.comment.clone().map(|id|(id,p.title())))else{return};
                if let Err(err)=comments::record(&mut s.editor,&id,&title){s.tone=Tone::Bad;s.status=err;return;}
                acknowledge(s);
                s.editor.page.comments.open=true;
                s.status="Answer posted to Comments".into();
            }));
        }
        actions=actions.child(spacer()).child(button("keep-answer","Done  ↵",Kind::Primary,true,acknowledge));
    }else{
        actions=actions.child(button("discard-preview","Discard  Esc",Kind::Plain,true,cancel)).child(spacer());
        if p.can_reselect(s){
            actions=actions.child(button("restore-target","Reselect",Kind::Primary,true,reselect));
        }else if error.is_none(){
            actions=actions.child(button("compare-preview",if p.wipe().is_some(){"Full preview"}else{"Compare"},Kind::Plain,true,|s|{
                if let Some(p)=s.editor.pending.as_mut(){p.run.wipe=if p.run.wipe>0.{0.}else{0.5};}
            })).child(button("accept","Apply  ↵",Kind::Primary,true,apply));
        }
    }
    let y=if p.targets.iter().filter_map(|id|e.scene.nodes.get(*id)).map(Node::bounds).reduce(|a,b|a.union(b))
        .is_some_and(|r|e.pan[1]+(r.center().y as f32)*e.z>e.viewport[1]*0.55){42.}else{(e.viewport[1]-222.).max(14.)};
    let mut body=col().key("run-review").role("dialog").label("Selection review")
        .absolute(left,y).w(w).h(146.).radius(14.).px(14.).py(9.)
        .border(1.,c(0x4e4441)).fill(c(0x181c20)).shadow(6.,24.,Color::BLACK.alpha(0.45)).gap(5.).hit()
        .child(row().h(26.).center_y().gap(7.)
            .child(chrome::glyph(chrome::LOCK,ORANGE))
            .child(label(p.target(),13.,600.,INK).min_w(0.).grow(1.).truncate())
            .child(label(if chat{"Read only"}else if active{"Preview"}else{"On device"},12.,510.,DIM))
            .child(chrome::icon("minimize-job","Hide review",chrome::CLOSE,false,|s,tx|{s.editor.ask=false;tx.blur()}).size(25.,25.)));
    body=body.child(col().grow(1.).min_h(0.).scroll(ScrollSpec::default())
        .child(label(error.unwrap_or(&text),14.,470.,if error.is_some(){FAIL}else{INK}).w(w-40.)));
    body.child(actions)
}
pub(in crate::view) fn badge(s:&State,mut stage:El,error:Option<&str>)->El{
    let e=&s.editor;
    let Some(p)=&e.pending else{return stage};
    let [w,h]=e.viewport;
    if w<=0.||h<=0.{return stage;}
    let at=|[x,y]:[f64;2]|[e.pan[0]+x as f32*e.z,e.pan[1]+y as f32*e.z];
    let r=p.targets.iter().filter_map(|i|e.scene.nodes.get(*i)).map(Node::bounds).reduce(|a,b|a.union(b));
    let [ox,oy]=at(p.run.origin);
    let [tx,ty]=r.map(|r|at([r.x1,r.y0])).unwrap_or([w/2.,h/2.]);
    let now=Instant::now();
    let progress=if !crate::view::chrome::reduced(s) && p.run.flying(now) {
        (now.saturating_duration_since(p.run.start).as_secs_f32()/jobs::TRAVEL.as_secs_f32()).clamp(0.,1.)
    }else{1.};
    let ease=1.-(1.-progress).powi(3);
    let x=(ox+(tx-ox)*ease).clamp(4.,(w-22.).max(4.));
    let y=(oy+(ty-oy)*ease-112.*ease*(1.-ease)).clamp(24.,(h-97.).max(24.));
    let ready=p.ready()&&progress>=1.;
    let ink=if ready{0x89ecc0}else{ORANGE};
    if let Some(r)=r {
        let [l,t]=at([r.x0,r.y0]);
        let (bw,bh)=(r.width() as f32*e.z,r.height() as f32*e.z);
        if l+bw>0.&&l<w&&t+bh>0.&&t<h&&bw<100000.&&bh<100000.{
            stage=stage.child(el().absolute(l-4.,t-4.).size(bw+8.,bh+8.).radius(5.)
                .border(1.,c(ink).alpha(if ready{0.60}else{0.36+0.44*ease})));
        }
    }
    let path=rune::Path::from_svg("M1 1L18 9L11 11L8 18Z");
    stage=stage.child(rune::canvas(Shape::new().fill_path(&path,c(ink)).stroke_path(&path,1.1,LineCap::Round,c(0x271813))).absolute(x,y).size(20.,20.).a11y_hidden());
    if !e.ask {
        let elapsed=p.run.tick;
        let name=if ready {if p.response_only(){"Read answer"}else{"Review"}}else if p.on_device(){"Working"}else{"Waiting"};
        let label_text=if ready {name.to_string()}else{format!("{name}  {}:{:02}",elapsed/60, elapsed%60)};
        let bw=if ready{113.}else{133.};
        let px=if x+bw+12.<w{x+12.}else{x-bw+6.};
        stage=stage.child(row().key("job-badge").role("button").focusable(true).label(format!("{} · {label_text}",p.target()))
            .absolute(px.clamp(4.,(w-bw-5.).max(4.)),(y-33.).max(5.)).h(28.).w(bw)
            .center().gap(7.).radius(14.).fill(c(0x181c20)).border(1.,c(ink).alpha(0.72)).hover(c(0x303439))
            .on_press(review).child(el().size(6.,6.).radius(3.).fill(c(ink))).child(label(label_text,12.,580.,ink)));
    }else if p.on_device(){
        stage=stage.child(panel(s,p,error));
    }
    stage
}
