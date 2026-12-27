#![cfg(windows)]
use hyper_lsp_core::{editor::{Action,Editor,Entry},shared::{Runtime,WorkspaceFiles},*};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::{sync::Arc,path::PathBuf,collections::BTreeMap,time::Instant};
const ROOT:&str="file:///frontend/";

use std::sync::atomic::{AtomicBool,Ordering::SeqCst};
struct Disk(AtomicBool);
impl WorkspaceFiles for Disk{
 fn current(&self)->bool{self.0.load(SeqCst)}
 fn visit(&self,_:&Cancellation,f:&mut dyn FnMut(&str)->Result<()>)->Result<()>{f("file:///frontend/a.ts")}
 fn read(&self,u:&str)->Result<Arc<str>>{assert_eq!(u,"file:///frontend/a.ts");Ok("fetch('/first');".into())}
}
#[test]
fn tail(){
 let dir=std::env::temp_dir().join(format!("tail-{}",std::process::id()));std::fs::create_dir(&dir).unwrap();
 for epoch in 0..2 {
 let budget=Arc::new(Budget::new(100_000_000));let rt=Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap();
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let (a,b)=(rt.session("A").unwrap(),rt.session("B").unwrap());
 if epoch==0{rt.apply(&[Change::Edit{session:"A".into(),document:Document{uri:"file:///frontend/z.ts".into(),version:1},text:format!("/*{}*/\r\n/*😀*/ fetch('/last',{{method:verb}})","x".repeat(2_000_000)).into()}]).unwrap();}
 for (id,s) in [("A",a),("B",b)]{
 let disk=Arc::new(Disk(AtomicBool::new(true)));
 let p=web.provider_with_files(s,disk.clone()).unwrap();let h=p.attach("W",json!({}),2_000_000).unwrap();
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":id,"revision":h.revision(),"requestId":"routes","operation":"routes","query":"/","limit":1})).unwrap();
 let c=Cancellation::default();
 let page=p.routes_page(&h,&q,&c).unwrap();
 assert_eq!(page.items[0].path,"/first");
 if id=="A" && epoch==0{
 assert_eq!(page.status,Status::Partial);assert!(!page.complete);
 q.cursor=Some(page.next_cursor.unwrap());let next=p.routes_page(&h,&q,&c).unwrap();
 let row=&next.items[0];assert_eq!(row.path,"/last");assert_eq!(row.method,"ANY");assert_eq!(row.range.start.line,1);assert!(next.next_cursor.is_none());
 }else{assert!(page.next_cursor.is_none());}
 let cancelled=Cancellation::default();cancelled.cancel();
 assert!(matches!(p.routes_page(&h,&q,&cancelled),Err(Status::Cancelled)));
 disk.0.store(false,SeqCst);assert!(p.routes_page(&h,&q,&c).is_err());
 p.release(&h,None,"done");
 }
 let stats=rt.cache_stats().unwrap();eprintln!("TAIL {epoch} {} {} {} {}",web.parses(),stats.hits,stats.writes,budget.peak());
 if epoch==1{assert_eq!(web.parses(),0);assert_eq!(stats.writes,0);}
 drop(rt);assert_eq!(budget.in_use(),0);
 }}
