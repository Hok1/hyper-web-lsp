import sys
from pathlib import Path
s=Path("src/lib.rs")
with s.open("a",encoding="utf8") as f:f.write("""
pub mod probe {
use std::{time::Instant,sync::atomic::{AtomicU64,Ordering}};
pub static TIME:[AtomicU64;4]=[const {AtomicU64::new(0)};4];
pub struct Timer(Instant,usize);
impl Timer{pub fn start(i:usize)->Self{Self(Instant::now(),i)}}
impl Drop for Timer {fn drop(&mut self){TIME[self.1].fetch_add(self.0.elapsed().as_nanos() as u64,Ordering::Relaxed);}}
}
""")
p=Path('src/provider/shared_web.rs')
s=p.read_text(encoding='utf8')
s=s.replace("let view = hosted::parse(","let syntax=crate::probe::Timer::start(0);let view = hosted::parse(",1).replace("serde_json::to_writer(out,", "drop(syntax);let _encoding=crate::probe::Timer::start(1);serde_json::to_writer(out,",1)
s=s.replace("h.file_facts(session, &self.spec, uri, c)", "{let _timer=crate::probe::Timer::start(2);h.file_facts(session, &self.spec, uri, c)}")
if "fn navigation_input" in s:
 a=s.index("let pair",s.index("fn navigation_input"))
 b=s.index("let file =",a)
 s=s[:a]+"let core=crate::probe::Timer::start(2);"+s[a:b]+"drop(core);"+s[b:]
p.write_text(s,encoding='utf8')
p=Path('src/provider.rs')
s=p.read_text(encoding='utf8').replace('let result = project.query_checked(', 'let results=crate::probe::Timer::start(3);let result = project.query_checked(').replace('        let cache = self.cache.lock()', '        let cache = self.cache.lock()')
a=s.index('if c.cancelled()',s.index('let results=crate::probe'))
s=s[:a]+'drop(results);'+s[a:]
p.write_text(s,encoding='utf8')