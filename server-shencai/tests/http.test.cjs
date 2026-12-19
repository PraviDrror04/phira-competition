'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawn}=require('node:child_process');
const C=require('../competition-core');
const root=path.resolve(__dirname,'..');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
test('two referee accounts / three rooms / simultaneous races and existing data', {timeout:55000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'phira-http-'));
  const password='test-only-password-A',passwordB='test-only-password-B';
  C.addReferee(path.join(directory,'referees.json'),'judge-a',password);
  C.addReferee(path.join(directory,'referees.json'),'judge-b',passwordB);
  fs.mkdirSync(path.join(directory,'uploads'),{recursive:true});
  fs.writeFileSync(path.join(directory,'uploads','fixture.pez'),'fixture chart file');
  fs.writeFileSync(path.join(directory,'uploads','fixture.pez.json'),JSON.stringify({name:'原上传谱面',ext:'.pez',createdAt:1}));
  fs.mkdirSync(path.join(directory,'respacks'),{recursive:true});
  fs.writeFileSync(path.join(directory,'respacks','TEST1.zip'),'fixture pack');
  fs.writeFileSync(path.join(directory,'respacks','TEST1.zip.json'),JSON.stringify({name:'原资源包'}));
  let child,base;
  async function launch(){
    const args=process.env.PHIRA_TEST_SHIM==='1'?['--require',path.join(__dirname,'http-test-shim.cjs'),path.join(root,'index.js')]:[path.join(root,'index.js')];
    child=spawn(process.execPath,args,{env:{...process.env,PORT:'0',HOST:'127.0.0.1',DATA_DIR:directory,REFEREE_PASSWORD:'fixture admin password',COUNTDOWN_MS:'10000',PUBLIC_URL:''},stdio:['ignore','pipe','pipe']});
    const port=await new Promise((resolve,reject)=>{
      let output='';
      const onData=b=>{output+=b.toString();const m=output.match(/listening on :(\d+)/);if(m){clearTimeout(timer);resolve(Number(m[1]));}};
      child.stdout.on('data',onData);child.stderr.on('data',b=>{output+=b.toString();});
      const timer=setTimeout(()=>reject(Error('启动超时: '+output)),8000);
      child.once('exit',code=>{clearTimeout(timer);reject(Error('服务退出 '+code+' '+output));});
    });
    base='http://127.0.0.1:'+port;
  }
  async function stop(){
    if(child&&child.exitCode===null){child.kill('SIGTERM');await new Promise(r=>child.once('exit',r));}
  }
  t.after(async()=>{await stop();fs.rmSync(directory,{recursive:true,force:true});});
  await launch();
  async function req(url,method='GET',data,token,status=200){
    const headers={};if(token)headers['x-referee-token']=token;
    if(data!==undefined)headers['Content-Type']='application/json';
    const res=await fetch(base+url,{method,headers,body:data===undefined?undefined:JSON.stringify(data)});
    const text=await res.text();
    assert.equal(res.status,status,url+': '+text);return JSON.parse(text);
  }
  const login=async(username,password)=>(await req('/api/referee/login','POST',{username,password})).token;
  const [a,b,a2,admin]=await Promise.all([login('judge-a',password),login('judge-b',passwordB),login('judge-a',password),login('admin','fixture admin password')]);
  assert.notEqual(a,a2);
  const adm=(token,route,data,status=200)=>req('/api/referee/rooms'+route,data===undefined?'GET':'POST',data,token,status);
  const player=(room,action,data,status=200)=>req('/api/rooms/'+room+'/'+action,data===undefined?'GET':'POST',data,undefined,status);
  const [ar,br,extra]=await Promise.all([adm(a,'',{title:'A'}),adm(b,'',{title:'B'}),adm(a2,'',{title:'A2'})]);
  const ac=ar.code,bc=br.code;
  assert.equal(new Set([ac,bc,extra.code]).size,3);
  assert.equal((await adm(a,'')).rooms.length,2);assert.equal((await adm(b,'')).rooms.length,1);
  assert.equal((await adm(admin,'')).rooms.length,0);
  await adm(a,'/'+bc,undefined,403);await adm(b,'/'+ac+'/start',{},403);
  assert.equal((await req('/api/referee/uploads','GET',undefined,a)).uploads[0].name,'原上传谱面');
  assert.equal((await req('/api/respack/codes')).packs[0].code,'TEST1');
  assert.equal(await (await fetch(base+'/api/respack/TEST1/file')).text(),'fixture pack');
  assert.equal(await (await fetch(base+'/api/chartfile/fixture')).text(),'fixture chart file');
  await req('/api/respack/TEST1','DELETE',undefined,b,403);
  // With production dependencies, test actual WebSocket ownership and multer upload path.
  if(process.env.PHIRA_TEST_SHIM!=='1'){
    const WS=require('ws');
    async function wsCheck(code,token,allowed){
      const ws=new WS(base.replace('http:','ws:')+'/ws?role=referee&code='+code+'&token='+token);
      await new Promise((resolve,reject)=>{
        const timeout=setTimeout(()=>{ws.terminate();reject(Error('WS test timeout'));},4000);
        ws.on('error',e=>{clearTimeout(timeout);reject(e);});
        if(allowed)ws.once('message',message=>{clearTimeout(timeout);try{assert.equal(JSON.parse(message).room.code,code);ws.close();resolve();}catch(e){reject(e);}});
        else ws.once('close',status=>{clearTimeout(timeout);try{assert.equal(status,4003);resolve();}catch(e){reject(e);}});
      });
    }
    await Promise.all([wsCheck(ac,a,true),wsCheck(bc,b,true),wsCheck(bc,a,false)]);
    const fd=new FormData();fd.append('file',new Blob(['PK\x03\x04fixture']),'new.pez');fd.append('name','裁判A专属谱面');
    const response=await fetch(base+'/api/referee/upload',{method:'POST',headers:{'x-referee-token':a},body:fd});
    assert.equal(response.status,200);
    const uploaded=await response.json();
    assert.equal((await req('/api/referee/uploads','GET',undefined,a)).uploads.some(x=>x.uploadId===uploaded.uploadId),true);
    assert.equal((await req('/api/referee/uploads','GET',undefined,b)).uploads.some(x=>x.uploadId===uploaded.uploadId),false);
    await adm(b,'/'+bc+'/chart',{source:'local',uploadId:uploaded.uploadId},404);
  }

  await Promise.all([adm(a,'/'+ac+'/chart',{source:'local',uploadId:'fixture'}),adm(b,'/'+bc+'/chart',{source:'local',uploadId:'fixture'})]);
  const [p,q]=await Promise.all([player(ac,'join',{name:'同名'}),player(bc,'join',{name:'同名'})]);
  const pBody=(j,extra={})=>({playerId:j.playerId,token:j.token,...extra});
  const [s1,s2]=await Promise.all([player(ac,'state'),player(bc,'state')]);
  await player(ac,'heartbeat',pBody(q,{round:s1.round,phase:'playing'}),403);
  await player(ac,'heartbeat',pBody(p,{round:s1.round,phase:'downloading',receivedBytes:30,totalBytes:100}));
  assert.equal((await adm(a,'/'+ac)).players[0].receivedBytes,30);
  await adm(a,'/'+ac+'/start',{},409);
  await player(ac,'ready',pBody(p,{round:s1.round,ready:false,downloaded:true}));
  let preparation=(await adm(a,'/'+ac)).players[0];
  assert.equal(preparation.downloaded,true);assert.equal(preparation.ready,false);assert.equal(preparation.phase,'downloaded');
  await player(ac,'heartbeat',pBody(p,{round:s1.round,phase:'ready'}));
  preparation=(await adm(a,'/'+ac)).players[0];
  assert.equal(preparation.ready,false);assert.equal(preparation.phase,'downloaded');
  await adm(a,'/'+ac+'/start',{},409);
  await player(ac,'ready',pBody(p,{round:s1.round,ready:true,downloaded:true}));
  await player(ac,'ready',pBody(p,{round:s1.round,ready:false}));
  preparation=(await adm(a,'/'+ac)).players[0];
  assert.equal(preparation.downloaded,true);assert.equal(preparation.ready,false);
  await adm(a,'/'+ac+'/start',{},409);
  await Promise.all([player(ac,'ready',pBody(p,{round:s1.round,ready:true,downloaded:true})),player(bc,'ready',pBody(q,{round:s2.round,ready:true,downloaded:true}))]);
  let first=await adm(a,'/'+ac+'/start',{}),second=await adm(b,'/'+bc+'/start',{});
  assert.ok(first.startAt-first.serverTime>=11900);
  const locked=await player(ac,'state');
  await player(ac,'ready',pBody(p,{round:locked.round,ready:false,downloaded:true}),409);
  assert.equal((await adm(a,'/'+ac)).players[0].ready,true);
  await adm(a,'/'+ac+'/cancel',{});
  let canceled=await adm(a,'/'+ac);assert.equal(canceled.roundNumber,1);assert.equal(canceled.roundHistory.length,0);
  assert.equal((await adm(b,'/'+bc)).status,'countdown');
  await player(ac,'ready',pBody(p,{round:s1.round,ready:true,downloaded:true}),409);
  await player(ac,'ready',pBody(p,{round:canceled.round,ready:true,downloaded:true}));
  first=await adm(a2,'/'+ac+'/start',{});
  // 两场独立比赛共用实际服务端时钟，但有各自时间戳和状态。
  await sleep(Math.max(first.startAt,second.startAt)-Date.now()+200);
  const [l1,l2]=await Promise.all([player(ac,'state'),player(bc,'state')]);
  assert.equal(l1.status,'playing');assert.equal(l2.status,'playing');assert.equal(l1.roundNumber,1);assert.equal(l2.roundNumber,1);
  await player(ac,'ready',pBody(p,{round:l1.round,ready:false}),409);
  await player(ac,'heartbeat',pBody(p,{round:l1.round,phase:'playing'}));
  assert.equal((await adm(a,'/'+ac)).players[0].phase,'playing');
  assert.equal((await adm(a,'/'+ac)).players[0].online,true);
  const scoreA=pBody(p,{round:l1.round,startAt:l1.startAt,acc:99.2,score:994321,maxCombo:400,perfect:403});
  const scoreB=pBody(q,{round:l2.round,startAt:l2.startAt,acc:95.1,score:921123});
  await player(ac,'score',{...scoreA,round:l1.round-1},409);
  await adm(a,'/'+ac+'/finish',{},409);
  await Promise.all([player(ac,'score',scoreA),player(bc,'score',scoreB)]);
  await player(ac,'score',scoreA);await player(ac,'score',{...scoreA,score:1},409);
  await Promise.all([adm(a,'/'+ac+'/finish',{}),adm(b,'/'+bc+'/finish',{})]);
  const recordsA=await player(ac,'state?includeHistory=1'),recordsB=await player(bc,'state?includeHistory=1');
  assert.equal(recordsA.roundHistory[0].players[0].score,994321);assert.equal(recordsB.roundHistory[0].players[0].score,921123);
  await adm(a,'/'+ac+'/reset',{});
  assert.equal((await adm(a,'/'+ac)).roundNumber,2);
  assert.equal((await adm(b,'/'+bc)).status,'finished');
  await player(ac,'score',scoreA,409);
  await req('/api/referee/logout','POST',{},a2);
  await req('/api/referee/me','GET',undefined,a2,401);
  assert.equal((await req('/api/referee/me','GET',undefined,a)).referee.id,'judge-a');
  for(const file of ['/referee.html','/referee-v2.js','/referee-v2.css','/player.html'])assert.equal((await fetch(base+file)).status,200);
  await stop();await launch();
  const newA=await login('judge-a',password);const recovered=await adm(newA,'/'+ac);
  assert.equal(recovered.roundHistory[0].players[0].score,994321);
  assert.equal(recovered.roundNumber,2);assert.equal((await adm(newA,'')).rooms.length,2);
  assert.equal(JSON.stringify(recovered).includes(p.token),false);
});
