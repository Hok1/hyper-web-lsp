#![cfg(windows)]
use hyper_lsp_core::{editor::{Action,Editor,Entry},shared::{Runtime,WorkspaceFiles},*};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::{sync::Arc,path::PathBuf,collections::BTreeMap,time::Instant};
const ROOT:&str="file:///frontend/";
use std::sync::atomic::{AtomicUsize,Ordering::SeqCst};
static READS:AtomicUsize=AtomicUsize::new(0);
struct Manifest(BTreeMap<String,PathBuf>);
impl WorkspaceFiles for Manifest {
 fn visit(&self,c:&Cancellation,f:&mut dyn FnMut(&str)->Result<()>)->Result<()>{for uri in self.0.keys(){if c.cancelled(){return Err(Error::Cancelled)} f(uri)?;}Ok(())}
 fn read(&self,u:&str)->Result<Arc<str>>{let _t=hyper_web_lsp::perf::start(6+hyper_web_lsp::perf::FACT.load(SeqCst) as usize);READS.fetch_add(1,SeqCst);Ok(std::fs::read_to_string(self.0.get(u).ok_or(Error::Denied)?).map_err(|_|Error::Missing)?.into())}
}
#[cfg(feature="persistent")]
#[test]
fn public_manifest(){
 let paths=std::fs::read_to_string("../inputs.txt").unwrap();
 let mut baseline=None;let mut local=None;
 for trial in 0..3{
 for single in [false,true] {
 let files=Arc::new(Manifest(paths.lines().filter(|p|!single || *p=="src/api/system/user.js").map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect()));
 assert_eq!(files.0.len(),if single{1}else{166}); // 165 sources plus package.json
 let dir=std::env::temp_dir().join(format!("perf-{}-{trial}-{single}",std::process::id()));
 std::fs::create_dir(&dir).unwrap();
 for round in if trial==1{[1,2,0]}else{[0,1,2]}{
 let budget=Arc::new(Budget::new(100_000_000));
 let rt=if round==0{Runtime::new("W",ROOT,budget.clone()).unwrap()}else{Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap()};
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files.clone()).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let c=Cancellation::default();
 let rev=h.revision();
 for limit in [200,17]{if limit==17 && (single || round!=2){continue} let before=web.parses(); READS.store(0,SeqCst);hyper_web_lsp::perf::take();
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"r","operation":"routes","limit":limit,"query":"/"})).unwrap();
 let start=Instant::now();let mut rows=vec![];let mut pages=0;
 loop{
 let page=p.routes_page(&h,&q,&c).unwrap();
 if !single{assert_eq!(page.status,Status::Partial);
 assert!(!page.complete && page.reason.as_ref().is_some_and(|r|!r.is_empty()));
 }pages+=1;
 rows.extend(page.items);
 if page.next_cursor.is_none(){break}
 q.cursor=page.next_cursor;
 }
 let exact=rows.iter().filter(|x|x.confidence==Confidence::Exact).count();

 let elapsed=start.elapsed().as_micros();let times=hyper_web_lsp::perf::take();
 let stats=rt.cache_stats().ok().map(|s|(s.hits,s.writes));
 eprintln!("STAGE {trial} {single} {round} {limit} {elapsed} {times:?} {} {} {stats:?} {} {}",READS.load(SeqCst),web.parses()-before,rows.len(),budget.peak());
 let subset:Vec<_>=rows.iter().filter(|x|x.uri.ends_with("/src/api/system/user.js")).collect();
 assert!(subset.iter().any(|x|x.path=="/system/user/list"));
 let value=serde_json::to_value(&subset).unwrap();
 assert_eq!(local.get_or_insert_with(||value.clone()),&value);
 if single{assert_eq!(rows.len(),subset.len())}else{
 assert_eq!((rows.len(),exact,pages),(120,80,if limit==17{8}else{1}));
 let value=serde_json::to_value(&rows).unwrap();
 assert_eq!(baseline.get_or_insert_with(||value.clone()),&value);}
 if round==2{assert_eq!(web.parses(),0);}
 }
 p.release(&h,None,"done");drop((p,h,rt));assert_eq!(budget.in_use(),0);
 }}}}
