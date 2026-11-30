// Pairs, signs in and controls a virtual screen through a real browser; see run.sh.
import {spawn,execSync} from 'node:child_process'; import {readFileSync} from 'node:fs';
const [,,H,cdp,evlog]=process.argv; const port=16868;const U=`https://127.0.0.1:${port}/`;
const env={PATH:process.env.PATH,HOME:H,XDG_RUNTIME_DIR:H+'/run'}; const cfg=H+'/cfg/agent_config.json', sleep=ms=>new Promise(r=>setTimeout(r,ms));
const cli=a=>execSync(`${H}/lm ${a} --config ${cfg}`,{env}).toString();
const v=await (await fetch(`http://127.0.0.1:${cdp}/json/version`)).json();
const ws=new WebSocket(v.webSocketDebuggerUrl); await new Promise(r=>ws.onopen=r);
let n=0;const wait={};const logs=[];ws.onmessage=m=>{const d=JSON.parse(m.data);if(d.id)wait[d.id]?.(d);else if(/exceptionThrown|Log.entryAdded|consoleAPICalled/.test(d.method))logs.push(JSON.stringify(d.params).slice(0,400))};
const c=(method,params={},sessionId)=>new Promise(r=>{wait[++n]=r;ws.send(JSON.stringify({id:n,method,params,sessionId}))});
const {result:{targetInfos}}=await c('Target.getTargets');const targetId=targetInfos.find(t=>t.type==='page').targetId;
const {result:{sessionId:s}}=await c('Target.attachToTarget',{targetId,flatten:true});
for(const d of ['Page','Runtime','Log','Security'])await c(d+'.enable',{},s);
await c('Security.setIgnoreCertificateErrors',{ignore:true},s);
await c('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false},s);
const ev=async e=>{const r=await c('Runtime.evaluate',{expression:e,awaitPromise:true,returnByValue:true},s);return r.result?.exceptionDetails?JSON.stringify(r.result.exceptionDetails).slice(0,300):r.result?.result?.value};
const until=async(e,t=20)=>{for(let i=0;i<t*5;i++){if(await ev(e)===true)return true;await sleep(200)}return false};
const on=i=>`!document.getElementById('${i}').hidden`;
const stats=async()=>JSON.parse(await ev('lunaris.stats().then(JSON.stringify)')||'{}');
const pass=spawn(H+'/lm',['password','--random','--config',cfg],{env});let pout='';pass.stdout.on('data',d=>pout+=d);await new Promise(r=>pass.on('close',r));const pw=pout.match(/Password: (\S+)/)[1];
const tls=await import('node:tls');const fp=await new Promise(r=>{const k=tls.connect({port,host:'127.0.0.1',rejectUnauthorized:false},()=>{r(k.getPeerCertificate().fingerprint256);k.end()})});
const {createConnection}=await import('node:net');const ctl=o=>new Promise(r=>{const k=createConnection(H+'/cfg/control.sock');let b='';k.on('data',d=>{b+=d;if(b.includes('\n')){k.end();r(JSON.parse(b))}});k.write(JSON.stringify(o)+'\n')});
const before=(await ctl({cmd:'link'})).links;console.log('no secret for a LAN address before the fingerprint:',before.filter(l=>!l.address.startsWith('100.')).every(l=>!l.ready&&!l.link.includes('#')));
console.log('wrong fingerprint:',JSON.stringify(await ctl({cmd:'link',fingerprint:'00'.repeat(32)})).slice(0,40));
const links=(await ctl({cmd:'link',fingerprint:fp})).links;const link=links.find(l=>l.address.startsWith('192.168.'))??links[0];
await c('Page.navigate',{url:link.link},s);await until(on('check'));await sleep(400);
console.log('link gone from the address bar:',await ev('location.hash===""&&!location.href.includes("lm=")'));
const p=(await ctl({cmd:'pending'})).pending;console.log('same number:',await ev(`document.getElementById('number').textContent`)===p.check,'from',p.address===link.address);
console.log('allow:',JSON.stringify(await ctl({cmd:'answer',check:p.check,accept:true})));
console.log('on a LAN the password is asked:',await until(on('login')));console.log('what is said of GitHub is not said here:',await ev(`['guide','pitch','about','links'].every(i=>document.getElementById(i).hidden)`));
const login=()=>ev(`document.getElementById('password').value=${JSON.stringify(pw)};document.getElementById('login').requestSubmit()`);
await login();console.log('picture:',await until(`(document.getElementById('video')?.videoWidth||0)>0 && document.getElementById('video').currentTime>0.2`,25),'state:',await ev(`document.getElementById('state').textContent`));
await sleep(1500);console.log(JSON.stringify(await stats()));
const px=await ev(`(()=>{const v=document.getElementById('video'),k=document.createElement('canvas');k.width=v.videoWidth;k.height=v.videoHeight;const g=k.getContext('2d');g.drawImage(v,0,0);return [...g.getImageData(20,20,1,1).data].join()})()`);console.log('pixel (expect ~32,64,96):',px);
const ev0=()=>readFileSync(evlog,'utf8').trim().split('\n');
const mouse=(type,x,y,o={})=>c('Input.dispatchMouseEvent',{type,x,y,...o},s);
for(const [x,y] of [[640,360],[100,600],[1200,650]]){await mouse('mouseMoved',x,y);await sleep(250);console.log('move',x,y,'->',ev0().filter(l=>/ Motion/.test(l)).pop())}
await mouse('mousePressed',400,500,{button:'left',clickCount:1});await sleep(150);await mouse('mouseReleased',400,500,{button:'left',clickCount:1});await sleep(250);
await mouse('mousePressed',400,500,{button:'right',clickCount:1});await mouse('mouseReleased',400,500,{button:'right',clickCount:1});await sleep(250);
await mouse('mouseWheel',400,500,{deltaX:0,deltaY:100});await sleep(250);
const k=async(code,key,vk)=>{await c('Input.dispatchKeyEvent',{type:'keyDown',code,key,windowsVirtualKeyCode:vk},s);await sleep(60);await c('Input.dispatchKeyEvent',{type:'keyUp',code,key,windowsVirtualKeyCode:vk},s);await sleep(60)};
await k('KeyA','a',65);await k('Enter','Enter',13);await k('F5','F5',116);await sleep(300);
console.log(ev0().filter(l=>!/Motion/.test(l)).map(l=>l.split(' ').slice(1).join(' ')).join('\n'));
// held, then blur
await c('Input.dispatchKeyEvent',{type:'keyDown',code:'KeyB',key:'b',windowsVirtualKeyCode:66},s);await mouse('mousePressed',500,500,{button:'left',clickCount:1});await sleep(200);
await ev(`window.dispatchEvent(new Event('blur'))`);await sleep(300);console.log('after blur:',ev0().slice(-4).map(l=>l.split(' ').slice(1).join(' ')).join(' | '));
const a=await stats();await sleep(1000*(+process.env.SECS||15));const b=await stats();const dt=(b.at-a.at)/1000;
console.log('fps',((b.decoded-a.decoded)/dt).toFixed(1),'dropped',b.dropped-a.dropped,'mbps',((b.bytes-a.bytes)*8/dt/1e6).toFixed(1),'jitter ms',((b.jitterMs-a.jitterMs)/(b.emitted-a.emitted)).toFixed(1),'rtt',b.rttMs,'decode ms',((b.decodeMs-a.decodeMs)/(b.decoded-a.decoded)).toFixed(2),'first frame',b.firstFrame,'freezes',b.freezes,'audio',b.audioPackets,'enc',b.encoder);
console.log('udp:',execSync('ss -lnup').toString().split('\n').filter(l=>/:68[678]\d/.test(l)||/lm"/.test(l)).map(l=>l.split(/\s+/)[3]).join(' '));
for(let i=0,ok=0,N=30;i<N;i++){const x=50+((i*397)%1180),y=40+((i*211)%640);await mouse('mouseMoved',(x+600)%1280,y);await mouse('mousePressed',x,y,{button:'left',clickCount:1});await mouse('mouseReleased',x,y,{button:'left',clickCount:1});await sleep(60);const l=ev0().filter(l=>/ButtonPress .* 1 /.test(l)).pop().split(' ');if(Math.abs(l[2]-x)<3&&Math.abs(l[3]-y)<3)ok++;if(i==N-1)console.log('clicks in place',ok+'/'+N)}
{const ff=[];for(let i=0;i<8;i++){await ev(`document.getElementById('leave').click()`);await sleep(2200);await ev(`document.getElementById('go').click()`);await until('lunaris.stats().then(s=>!!s.firstFrame)',15);ff.push((await stats()).firstFrame)}console.log('first frames',ff.join(' '))}
// held key, then revoke while streaming
await ev(`document.getElementById('video').focus()`);await c('Input.dispatchKeyEvent',{type:'keyDown',code:'KeyC',key:'c',windowsVirtualKeyCode:67},s);await sleep(300);
if(process.env.LATENCY){}
await ev(`document.getElementById('leave').click()`);await sleep(500);await ev(`document.getElementById('out').click()`);await sleep(1500);console.log('signed out, password asked:',await until(on('login')));await login();console.log('in by the password:',await until(`!document.getElementById('session').hidden`));await sleep(2500);
console.log('link again:',await ev(`fetch('/api/pair-link',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({secret:${JSON.stringify(link.link.split('=')[1])},name:'x',public_key:'04'+'11'.repeat(64)})}).then(r=>r.status)`));
await ev(`document.getElementById('video').focus()`);await c('Input.dispatchKeyEvent',{type:'keyDown',code:'KeyC',key:'c',windowsVirtualKeyCode:67},s);await sleep(300);
const id=cli('devices').split(' ')[0];console.log(cli('revoke '+id).trim());await sleep(1500);
console.log('revoked: picture gone',await ev(`document.getElementById('session').hidden`),'msg',await ev(`document.getElementById('message').textContent`),'last:',ev0().slice(-1)[0]?.split(' ').slice(1).join(' '));
const f1=ev0().length;await mouse('mouseMoved',50,50);await sleep(500);console.log('input after revoke:',ev0().length-f1);
console.log('CONSOLE',logs.filter(l=>!/password|Password|401/i.test(l)).join('\n'));process.exit(0);
