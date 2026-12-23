"""Developer-only Playwright test. Never writes to the working book."""
import argparse, ctypes, json, os, re, shutil, subprocess, tempfile, time
from contextlib import ExitStack, closing
from pathlib import Path
from playwright.sync_api import sync_playwright
ROOT=Path(__file__).resolve().parents[1]
BACK=ROOT/'.claude/preview/pdf/backend'
arg=argparse.ArgumentParser()
arg.add_argument('--exe',type=Path,default=BACK/'PDFComplier.exe')
arg.add_argument('--runs',type=int,default=5)
arg.add_argument('--out',type=Path)
arg.add_argument('--check',action='store_true',help='test native preview, recovery and host interactions instead of timing')
arg.add_argument('--native',action='store_true')
arg.add_argument('--compare',type=Path,help='alternate with this baseline EXE, using an independent book copy')
arg.add_argument('--cpu',action='store_true',help='sample Windows CPU and Defender during each click')
arg.add_argument('--pause',type=float,default=7,help='minimum reading time before each click')
args=arg.parse_args()
if not args.check and not args.out:
    arg.error('--out is required for timed runs')
if args.compare and args.check:
    arg.error('use --compare only for timing')
if args.compare:
    baseline=args.out.with_name(args.out.stem+'-baseline.jsonl')
    if baseline.exists() or baseline.with_suffix('.png').exists():
        arg.error('choose a new baseline filename')
if args.out and (args.out.exists() or args.out.with_suffix('.png').exists()):
    arg.error('choose a new output filename for every batch')


class Cpu:
    """Two Windows PDH readings bracketing the click, normalized to the whole machine."""
    class Value(ctypes.Structure):
        _fields_ = [('status', ctypes.c_ulong), ('number', ctypes.c_double)]

    def __init__(self):
        self.pdh = ctypes.WinDLL('pdh')
        self.query = ctypes.c_void_p()
        self.counters = {}
        if self.pdh.PdhOpenQueryW(None, 0, ctypes.byref(self.query)):
            return
        for label, path in [('cpu_pct', r'\Processor(_Total)\% Processor Time'),
                            ('defender_pct', r'\Process(MsMpEng)\% Processor Time')]:
            counter = ctypes.c_void_p()
            if not self.pdh.PdhAddEnglishCounterW(self.query, path, 0, ctypes.byref(counter)):
                self.counters[label] = counter

    def sample(self):
        result = {}
        if self.query and not self.pdh.PdhCollectQueryData(self.query):
            for name, counter in self.counters.items():
                v = self.Value()
                # PDH_FMT_DOUBLE | PDH_FMT_NOCAP100 for multicore processes.
                rc = self.pdh.PdhGetFormattedCounterValue(counter, 0x8200, None, ctypes.byref(v))
                if not rc and v.status in (0, 1):
                    cores = (os.cpu_count() or 1) if name == 'defender_pct' else 1
                    result[name] = round(v.number / cores, 1)
        return result

    def close(self):
        if self.query:
            self.pdh.PdhCloseQuery(self.query)


# Sample only a small area around the changed line. The next animation frame
# is a conservative proxy for presentation, not physical display latency.
instrument=r"""
()=>{
const page=()=>document.querySelector('.pv-page[data-n="93"] canvas');
function crop(canvas) {
  const w=canvas.width,h=canvas.height;
  return canvas.getContext('2d').getImageData(Math.floor(w*.15),Math.floor(h*.247),
          Math.floor(w*.29),Math.floor(h*.025)).data;
}
window.installPaintCheck=()=>{
  const old=page(), before=crop(old);
  if(!before.some((x,i)=>i%4===0 && x<120)) throw Error('empty baseline');
  window.result=null;
  document.querySelector('#v-compile').addEventListener('click',()=>{
    const t=performance.now(), initial=old.dataset.renderer || 'pdfjs';
    let notified;
    function frame() {
      if(performance.now()-t>60000){window.result={error:'paint timeout'};return}
      const c=page();
      if (!notified && Floria.state.state==='ok') notified=Math.round(performance.now()-t);
      if(c && c!==old && c.width && c.height && PdfView.currentPage()===93){
        const r=c.getBoundingClientRect(), a=crop(c);
        let diff=0,ink=0;
        for(let i=0;i<a.length;i+=4){diff+=Math.abs(a[i]-before[i])>60;ink+=a[i]<120 && a[i+3]>0}
        if(diff>40 && ink>60 && r.top+r.height*.26>0 && r.top+r.height*.26<innerHeight){
          requestAnimationFrame(()=>{
            if(c!==page()) return frame();
            window.result={ms:Math.round(performance.now()-t),diff,ink,initial,
                           renderer:c.dataset.renderer||'pdfjs',notified};
          });
          return;
        }
      }
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  },{capture:true,once:true});
};
}
"""
def run(root, pw, exe, output, native):
    book=root/'PHYSIC'
    book.mkdir()
    for f in ['main.tex','main.pdf','main.synctex.gz','image','.build']:
        src=ROOT/'PHYSIC'/f
        (shutil.copytree if src.is_dir() else shutil.copy2)(src,book/f)
    source=book/'main.tex'
    if args.check:
        other=root/'SECOND'
        other.mkdir()
        for name in ['main.tex','main.pdf']:
            shutil.copy2(book/name,other/name)
    text=source.read_text(encoding='utf-8-sig')
    key='经典物理在解释微观现象'
    assert text.count(key)==1
    env=dict(os.environ,FLORIA_TEX_BIN=str(BACK/'tex/texmfs/install/miktex/bin/x64'))
    server=subprocess.Popen([str(exe.resolve()),'--port','0','--root',str(root),'--no-open'],stdout=subprocess.PIPE,creationflags=subprocess.CREATE_NO_WINDOW,env=env)
    cpu=Cpu() if args.cpu else None
    try:
        url=re.search(r'http://127\.0\.0\.1:\d+/',server.stdout.readline().decode()).group()
        with closing(pw.chromium.launch(channel='chrome',headless=True)) as browser:
            p=browser.new_page(viewport={'width':1280,'height':900},device_scale_factor=1)
            p.on('pageerror',lambda e:print('browser error',e,flush=True))
            paths=[]
            p.on('response',lambda r:paths.append((r.url.split('/api/')[-1].split('?')[0],r.status)))
            p.add_init_script("""localStorage.setItem('florialatex.pages.v1','{"PHYSIC":93}');localStorage.setItem('florialatex.pdfzoom.v2','fitpage');""")
            if args.check:
                from viewer_regression import check
                check(p,url,book,paths)
                return
            p.goto(url+'pdf/index.html#/p/PHYSIC')
            p.wait_for_selector('.pv-page[data-n="93"] canvas',timeout=35000)
            p.evaluate(instrument)
            print('Chrome',browser.version,output.name,flush=True)
            for i in range(1,args.runs+1):
                yield
                p.bring_to_front()
                # Never charge a cold spare or the previous run's background work to one version.
                p.wait_for_timeout(args.pause*1000)
                deadline=time.monotonic()+30
                while not any(f.stat().st_size for f in (book/'.build/floria').glob(f'warm_{server.pid}_*/ready.flag')):
                    if time.monotonic()>deadline:
                        raise RuntimeError('no warm XeLaTeX spare for this server')
                    p.wait_for_timeout(200)
                p.wait_for_function("!Floria.state.busy && Floria.state.book==='PHYSIC'")
                value=text if i==args.runs and i>1 else text.replace(key,('本次测试' if i%2 else '第二轮更改')+key)
                source.write_bytes(value.encode('utf-8'))
                paths.clear()
                p.evaluate('installPaintCheck()')
                if cpu: cpu.sample()
                p.locator('#v-compile').click()
                p.wait_for_function('window.result !== null',timeout=65000)
                row=p.evaluate('window.result')
                if cpu: row.update(cpu.sample())
                rec=json.loads((book/'.build/compile-history.jsonl').read_text(encoding='utf8').splitlines()[-1])
                assert rec['ok'] and rec['chunks']['rebuilt']==1 and rec['timings'][0]['cid']=='ch4',str(rec.get('error'))[:180]
                assert 'ms' in row,(row,paths[-10:])
                phase=rec['timings'][0]
                row.update(run=i,backend=rec['elapsed'],ready=phase.get('preload_ready'),
                           xe_ms=round(phase['xelatex_ms']),xdv_ms=round(phase['xdvipdfmx_ms']),
                           history=paths.count(('history',200)),render=paths.count(('render',200)),chrome=browser.version)
                if native:
                    assert row['initial']==row['renderer']=='native' and row['render'] and not row['history'],(row,paths)
                assert row['ready'],row
                print(row,flush=True)
                with output.open('a',encoding='utf8') as out:out.write(json.dumps(row)+'\n')
            p.wait_for_function("!Floria.state.busy")
            p.wait_for_timeout(3000)
            p.locator('.pv-page[data-n="93"]').screenshot(path=str(output.with_suffix('.png')))
    finally:
        if cpu: cpu.close()
        server.kill()
        server.wait()
        time.sleep(.4)


with sync_playwright() as pw, ExitStack() as stack:
    def setup(exe, output, native):
        tmp=stack.enter_context(tempfile.TemporaryDirectory(dir=ROOT,prefix='.paint-'))
        session=stack.enter_context(closing(run(Path(tmp), pw, exe, output, native)))
        next(session, None)
        return session

    sessions=[setup(args.exe, args.out, args.native or bool(args.compare))]
    if args.compare:
        sessions.insert(0,setup(args.compare, baseline, False))
    if not args.check:
        for i in range(args.runs):
            # Alternate which version goes first. Never run two compilations together.
            for session in (sessions if i%2==0 else reversed(sessions)):
                next(session, None)
