// Render the wiki's recorded-command walkthrough to a portable, captioned MP4.
// Prerequisites: local Chrome, ffmpeg and ffprobe. No package installation.
import {spawn} from 'node:child_process';
import {parseArgs} from 'node:util';
import {mkdir,writeFile,copyFile} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import {openWiki,delay} from './wiki_browser.mjs';

const {values}=parseArgs({options:{out:{type:'string'},site:{type:'string',default:'docs/wiki'}}});
if(!values.out)throw new Error('Supply --out with a fresh evidence directory');
const out=resolve(values.out),site=resolve(values.site);
await mkdir(out,{recursive:true});
const browser=await openWiki({root:site,output:out,width:1920,height:1080});
const video=join(out,'computwin-walkthrough.mp4');
const fps=8,duration=104;
const argv=['-hide_banner','-nostdin','-n','-f','image2pipe','-vcodec','mjpeg','-framerate',String(fps),'-i','pipe:0',
  '-an','-vf','fps=24','-c:v','libx264','-preset','fast','-crf','20','-pix_fmt','yuv420p','-movflags','+faststart',
  '-metadata','title=CompuTwin: from machine facts to verified code',
  '-metadata','comment=Captioned edited walkthrough of recorded local MCP and Python execution. Physical NUMA affinity unbound.',video];
let encoder,completion,encoderError,encoderExit;const errors=[];
try {
  await browser.client.send('Page.navigate',{url:browser.base+'/walkthrough-player.html?capture=1'});
  for(let i=0;i<100;i++){if(await browser.client.evaluate('window.__demoReady===true'))break;await delay(100);}
  if(!await browser.client.evaluate('window.__demoReady===true'))throw new Error('Walkthrough data did not load');
  const chapters=await browser.client.evaluate('window.__demoChapters');
  await writeFile(join(out,'chapters.json'),JSON.stringify(chapters,null,2)+'\n');
  const stamp=s=>`${String(Math.floor(s/3600)).padStart(2,'0')}:${String(Math.floor(s/60)%60).padStart(2,'0')}:${String(s%60).padStart(2,'0')}.000`;
  const captions='WEBVTT\n\n'+chapters.map(c=>`${stamp(c.start)} --> ${stamp(c.end)}\n${c.caption}\n`).join('\n');
  await writeFile(join(out,'computwin-walkthrough.vtt'),captions);
  for(const [index,chapter] of chapters.entries()){
    await browser.client.evaluate(`window.setDemoTime(${(chapter.start+chapter.end)/2})`);
    const overflow=await browser.client.evaluate(`(()=>{const s=document.querySelector('#scene');const bottom=s.getBoundingClientRect().bottom;return [...s.querySelectorAll('*')].filter(e=>e.getBoundingClientRect().bottom>bottom+2).map(e=>({tag:e.tagName,bottom:e.getBoundingClientRect().bottom,text:e.textContent.slice(0,80)}));})()`);
    const frame=await browser.client.send('Page.captureScreenshot',{format:'png'});
    await writeFile(join(out,`chapter-${index+1}.png`),Buffer.from(frame.data,'base64'));
    if(overflow.length)throw new Error('Scene overlaps caption: '+JSON.stringify({chapter:chapter.name,overflow}));
  }
  await browser.client.evaluate('window.setDemoTime(0)');
  const poster=await browser.client.send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(out,'computwin-walkthrough.png'),Buffer.from(poster.data,'base64'));
  encoder=spawn('ffmpeg',argv,{stdio:['pipe','ignore','pipe']});
  encoder.stderr.on('data',data=>errors.push(data));
  // Observe failures immediately; an unawaited rejecting completion promise
  // can terminate Node before finally has shut down the owned browser.
  completion=new Promise(resolve=>{
    encoder.once('error',error=>{encoderError=error;errors.push(Buffer.from(String(error)+'\n'));});
    encoder.once('close',(code,signal)=>{encoderExit={code,signal};resolve(encoderExit);});
  });
  encoder.stdin.on('error',error=>{encoderError??=error;});
  for(let frame=0;frame<fps*duration;frame++){
    if(encoderError)throw encoderError;
    if(encoderExit)throw new Error('ffmpeg exited before all frames were written: '+JSON.stringify(encoderExit));
    await browser.client.evaluate(`window.setDemoTime(${frame/fps})`);
    const screenshot=await browser.client.send('Page.captureScreenshot',{format:'jpeg',quality:90});
    await new Promise((resolve,reject)=>{
      encoder.stdin.write(Buffer.from(screenshot.data,'base64'),error=>error?reject(encoderError??error):resolve());
    });
    if(frame%(fps*10)===0)console.log(`Rendered ${frame/fps}s / ${duration}s`);
  }
  encoder.stdin.end();const {code:exitCode,signal}=await completion;
  if(encoderError)throw encoderError;
  if(exitCode!==0)throw new Error('ffmpeg exit '+exitCode+(signal?' ('+signal+')':''));
  for(const ext of ['mp4','vtt','png'])await copyFile(join(out,'computwin-walkthrough.'+ext),join(site,'assets/computwin-walkthrough.'+ext));
  await writeFile(join(out,'checkpoint.json'),JSON.stringify({status:'rendered',duration_seconds:duration,width:1920,height:1080,output_fps:24,
    source:'docs/wiki/walkthrough-player.html with assets/demonstration.json',audio:'none; captions are burned in and supplied as WebVTT',ffmpeg:argv},null,2)+'\n');
  console.log('Rendered:',video);
} catch(error) {
  await writeFile(join(out,'checkpoint.json'),JSON.stringify({status:'failed',error:String(error),ffmpeg:argv},null,2)+'\n');
  throw error;
} finally {
  if(encoder&&encoder.exitCode===null&&encoder.signalCode===null)encoder.kill('SIGTERM');
  await completion;
  try {await writeFile(join(out,'ffmpeg.stderr.log'),Buffer.concat(errors));}
  finally {await browser.close();}
}
