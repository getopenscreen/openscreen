import {createServer} from 'node:http';
import {writeFileSync,readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
const server=createServer((req,res)=>{
 const second=req.url==='/b';
 setTimeout(()=>{res.setHeader('content-type','text/html');res.end(`<body style="margin:0;background:${second?'#0000ff':'#ff0000'}"><script>
 const heavy=innerWidth>1000;
 if(heavy){
 const c=document.body.appendChild(document.createElement('canvas'));c.width=innerWidth;c.height=innerHeight;
 const ctx=c.getContext('2d');function paint(t){for(let i=0;i<1800;i++){ctx.fillStyle='hsl('+((i+t/10)%360)+' 80% 50%)';ctx.fillRect(40+(i*103)% (c.width-80),40+(i*71)% (c.height-80),23,21)}requestAnimationFrame(paint)}requestAnimationFrame(paint);}
 onmousedown=()=>document.body.style.background='#00ff00';
 </script>`);},second?650:0);
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
for(const [size,mode,run] of [...Array.from({length:6},(_,i)=>['normal','clean',i]),['heavy','clean',0],['heavy','hang',0],['normal','stop',0],['heavy','stop',0]]){
 for(const rev of (['open','detach','closed-detach'].includes(mode)?['head']:['head','base'])){
 const name=[size,mode,rev,run].join('-');
 writeFileSync('scenario.mjs',`
 export const url='http://127.0.0.1:${server.address().port}/a';
 export const viewport=${size==='heavy'?'{width:1280,height:720}':'{width:320,height:180}'};
 export const scale=2;
 let armed=false, injected=false, replacement=false;
 const mode='${mode}';
 export function prepare(page){
 if(mode==='clean')return;
 const ctx=page.context(),open=ctx.newCDPSession.bind(ctx);
 ctx.newCDPSession=async (...args)=>{
 if(replacement&&mode==='open')throw Error('injected session creation error');
 const session=await open(...args),send=session.send.bind(session);
 session.send=async(method,params)=>{
 if(method==='Page.captureScreenshot'&&armed&&!injected){
 injected=true;replacement=true;
 if(mode==='hang'||mode==='stop'){console.error('injected '+Date.now());return new Promise(()=>{}); }
 throw Error('injected screenshot rejection');
 }
 return send(method,params);
 };
 if(mode==='detach'||mode==='closed-detach')session.detach=async()=>{throw Error(mode==='detach'?'injected detach error':'Session closed');};
 return session;
 };
 }
 export async function run(s){
 await s.move(80,60,150);if(mode!=='stop')armed=true;
 await s.page.goto(url.replace(/a$/,'b'),{waitUntil:'domcontentloaded'});
 await s.wait(150); await s.click();
 await s.wait(300); if(mode==='stop'){armed=true; while(!injected) await s.wait(5);}
 }`);
 const start=performance.now();
 const result=await new Promise(resolve=>import('node:child_process').then(({execFile})=>execFile(process.execPath,[rev+'.mjs','scenario.mjs',name+'.mp4'],{timeout:25000,env:{...process.env,KEEP_FRAMES:'1'}},(error,stdout,stderr)=>resolve({error,stdout,stderr}))));
 const row={name,wallMs:Math.round(performance.now()-start),exit:result.error?.code??0,killed:result.error?.killed??false,stderr:result.stderr};
 if(!result.error){
 Object.assign(row,JSON.parse(result.stdout));
 const durations=[...readFileSync(name+'.mp4.frames/list.txt','utf8').matchAll(/duration ([\d.]+)/g)].map(m=>Math.round(Number(m[1])*1000));
 const sorted=durations.slice(0,-1).sort((a,b)=>a-b);
 Object.assign(row,{sourceFrames:durations.length,medianGapMs:sorted[Math.floor(sorted.length/2)],p95GapMs:sorted[Math.floor(sorted.length*.95)],maxGapMs:sorted.at(-1),maxEstimatedHeldSlots:Math.ceil(sorted.at(-1)*30/1000)-1,gapsOver67ms:sorted.filter(x=>x>67).length});
 const decoded=spawnSync('ffmpeg',['-v','error','-i',name+'.mp4','-vf','crop=16:16:0:0,scale=1:1,format=rgb24','-f','rawvideo','-']).stdout;
 const pointer=JSON.parse(readFileSync(name+'.mp4.pointer.json'));
 const click=pointer.events.find(e=>e.click);
 let green=-1,blue=-1;
 for(let i=0;i<decoded.length;i+=3){if(green<0&&decoded[i+1]>150)green=i/3;if(blue<0&&decoded[i+2]>150)blue=i/3;}
 Object.assign(row,{encodedFrames:decoded.length/3,firstBlueMs:blue<0?null:Math.round(blue*1000/30),firstGreenMs:green<0?null:Math.round(green*1000/30),pointerClickMs:click?.at,pointerX:click?.x,pointerY:click?.y,clickVisualDeltaMs:green<0?null:Math.round(green*1000/30-click.at)});
 }
 console.log(JSON.stringify(row));
 }
}
server.close();
