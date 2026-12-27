from pathlib import Path
p=Path('web/src/lib.rs')
p.write_text(p.read_text(encoding='utf8')+"""
pub mod ticks{
 use std::{sync::atomic::{AtomicU64,Ordering::Relaxed},time::Instant};
 static T:[AtomicU64;10]=[const{AtomicU64::new(0)};10];
 static N:[AtomicU64;10]=[const{AtomicU64::new(0)};10];
 pub struct Guard(usize,Instant);
 impl Drop for Guard{fn drop(&mut self){T[self.0].fetch_add(self.1.elapsed().as_nanos() as u64,Relaxed);N[self.0].fetch_add(1,Relaxed);}}
 pub fn start(i:usize)->Guard{Guard(i,Instant::now())}
 pub fn take()->Vec<(u64,u64)>{(0..10).map(|i|(N[i].swap(0,Relaxed),T[i].swap(0,Relaxed)/1000)).collect()}
}
""",encoding='utf8')
def patch(file,*pairs):
 p=Path("web/src/"+file+".rs")
 s=p.read_text(encoding="utf8")
 for i,a,b in pairs:
  assert a in s,(file,a)
  s=s.replace(a,b.replace("!",f"let _t{i}=crate::ticks::start({i});",1),1)
 p.write_text(s,encoding='utf8')
patch("provider",(0,"let result = h.visit_files","!let result = h.visit_files"),(5,"let result = project.query_checked","!let result = project.query_checked"),(6,"let file = WebAnalysis::decode_file(pair.facts.as_slice())?;","let file = {!WebAnalysis::decode_file(pair.facts.as_slice())?};"))
patch("provider/shared_web",(2,"let view = hosted::parse(","!let view = hosted::parse("),(3,"serde_json::to_writer(out","drop(_t2);!serde_json::to_writer(out"),(4,"h.read_with_facts(session","!h.read_with_facts(session"),(7,"h.file_facts(session","!h.file_facts(session"))
patch("provider/hosted",(8,"let (items, partial_reason) = build(view, &others, &project, &available);","let (items, partial_reason) = {!build(view, &others, &project, &available)};"))
