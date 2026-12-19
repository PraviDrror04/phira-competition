'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn}=require('node:child_process');
const C=require('../competition-core'),BP=require('../bp-core');
const root=path.resolve(__dirname,'..');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
test('BP state machine: all draws exclude both bans; no stale/double bans; independent rooms',()=>{
  const make=()=>({bpMode:true,status:'waiting',playedRounds:0,round:0,players:new Map([['a',{id:'a',name:'A'}],['b',{id:'b',name:'B'}]])});
  const charts=Array.from({length:6},(_,i)=>({source:'local',id:String(i),name:'chart-'+i,downloadUrl:'http://fixture/chart/'+i}));
  for(let i=0;i<300;i++){
    const a=make(),b=make();BP.open(a,charts);BP.open(b,charts);
    assert.throws(()=>BP.ban(a,'a',b.bp.id,1),/变化/);
    assert.throws(()=>BP.draw(a,a.bp.id),/都禁谱/);
    BP.ban(a,'a',a.bp.id,0);assert.throws(()=>BP.ban(a,'a',a.bp.id,2),/一张/);
    assert.throws(()=>BP.ban(a,'b',a.bp.id,0),/对手禁用/);
    BP.ban(a,'b',a.bp.id,5);
    assert.equal(a.bp.status,'awaiting_draw');assert.equal(b.bp.bans.length,0);
    assert.equal(BP.draw(a,a.bp.id).duplicate,false);
    assert.ok([1,2,3,4].includes(a.bp.pickedSlot));
    const selected=a.bp.pickedSlot;assert.equal(BP.draw(a,a.bp.id).duplicate,true);assert.equal(a.bp.pickedSlot,selected);
    assert.equal(BP.canStart(a),false);a.chart=charts[selected];assert.equal(BP.canStart(a),true);
    assert.ok(!('downloadUrl'in BP.view(a.bp).candidates[0]));
    a.players.delete('b');assert.equal(BP.canStart(a),false);
  }
});
test('HTTP BP: authenticated bans, two players, referee draw, persistence and next-round integration',{timeout:45000},async t=>{
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'shencai-bp-'));
  const password='only-test-password-2026';
  C.addReferee(path.join(dir,'referees.json'),'other-ref',password);
  fs.mkdirSync(path.join(dir,'uploads'),{recursive:true});
  for(let i=1;i<=7;i++){
    fs.writeFileSync(path.join(dir,'uploads','bp'+i+'.pez'),'fixture');
    fs.writeFileSync(path.join(dir,'uploads','bp'+i+'.pez.json'),JSON.stringify({name:'候选 '+i,ext:'.pez',owner:i===7?'other-ref':null}));
  }
  let child,base;
  async function launch(){
    const args=process.env.PHIRA_TEST_SHIM==='1'?['--require',path.join(__dirname,'http-test-shim.cjs'),path.join(root,'index.js')]:[path.join(root,'index.js')];
    child=spawn(process.execPath,args,{env:{...process.env,PORT:'0',HOST:'127.0.0.1',DATA_DIR:dir,REFEREE_PASSWORD:password,COUNTDOWN_MS:'10000',PUBLIC_URL:''},stdio:['ignore','pipe','pipe']});
    const port=await new Promise((resolve,reject)=>{
      let output='';const timeout=setTimeout(()=>reject(Error('启动超时 '+output)),8000);
      child.stdout.on('data',buf=>{output+=buf;const m=output.match(/listening on :(\d+)/);if(m){clearTimeout(timeout);resolve(+m[1]);}});
      child.stderr.on('data',buf=>output+=buf);child.once('exit',code=>{clearTimeout(timeout);reject(Error('服务端退出 '+code+' '+output));});
    });
    base='http://127.0.0.1:'+port;
  }
  async function stop(){if(child&&child.exitCode===null){child.kill('SIGTERM');await new Promise(r=>child.once('exit',r));}}
  t.after(async()=>{await stop();fs.rmSync(dir,{recursive:true,force:true});});
  await launch();
  async function req(route,data,token,status=200){
    const headers={};if(token)headers['x-referee-token']=token;if(data!==undefined)headers['Content-Type']='application/json';
    const res=await fetch(base+route,{method:data===undefined?'GET':'POST',headers,body:data===undefined?undefined:JSON.stringify(data)});
    const raw=await res.text();assert.equal(res.status,status,route+': '+raw);return JSON.parse(raw);
  }
  const login=async username=>(await req('/api/referee/login',{username,password})).token;
  let owner=await login('admin'),outsider=await login('other-ref');
  const room=(await req('/api/referee/rooms',{title:'沉彩杯',bpMode:true},owner)).room,code=room.code;
  const normal=(await req('/api/referee/rooms',{title:'普通比赛'},outsider)).room;
  const ref=(action,data,status=200,token=owner)=>req('/api/referee/rooms/'+code+action,data,token,status);
  const play=(action,data,status=200)=>req('/api/rooms/'+code+action,data,undefined,status);
  const candidates=Array.from({length:6},(_,i)=>({source:'local',uploadId:'bp'+(i+1)}));
  await play('/join',{name:'旧客户端'},409);
  const a=await play('/join',{name:'A',bpCapable:true});
  await ref('/bp/open',{candidates},409);
  const b=await play('/join',{name:'B',bpCapable:true});
  await play('/join',{name:'C',bpCapable:true},409);
  await ref('/chart',candidates[0],409);
  await ref('/bp/open',{candidates:[...candidates.slice(0,5),candidates[0]]},400);
  await ref('/bp/open',{candidates:[...candidates.slice(0,5),{source:'local',uploadId:'bp7'}]},404);
  await ref('/bp/open',{candidates},403,outsider);
  let state=(await ref('/bp/open',{candidates})).room;
  const bpId=state.bp.id;
  assert.equal(state.chart,null);assert.equal(state.bp.roundNumber,1);assert.equal(state.bp.candidates.length,6);
  assert.equal(state.bp.candidates[0].downloadUrl,undefined);
  assert.equal((await req('/api/rooms/'+normal.code+'/state')).bpMode,false);
  await ref('/start',{force:true},409);
  await play('/ready',{playerId:a.playerId,token:a.token,ready:true,downloaded:true},409);
  await ref('/bp/draw',{bpId},409);
  const ban=(p,slot,status=200,id=bpId)=>play('/bp/ban',{playerId:p.playerId,token:p.token,bpId:id,slot},status);
  await ban({...a,token:'wrong'},0,403);
  await ban(a,0,409,'old');await ban(a,6,400);
  await ban(a,0);await ban(a,0);await ban(a,1,409);await ban(b,0,409);
  state=(await ban(b,5)).room;assert.equal(state.bp.bans.length,2);assert.equal(state.bp.status,'awaiting_draw');
  await ref('/bp/draw',{bpId},403,outsider);
  state=(await ref('/bp/draw',{bpId})).room;
  const picked=state.bp.pickedSlot,round=state.round;
  assert.ok([1,2,3,4].includes(picked));assert.equal(state.chart.id,candidates[picked].uploadId);
  const again=(await ref('/bp/draw',{bpId})).room;assert.equal(again.bp.pickedSlot,picked);assert.equal(again.round,round);
  await ref('/bp/cancel',{bpId,reason:'reroll'},409);await ref('/bp/open',{candidates},409);
  await stop();await launch();owner=await login('admin');
  state=await ref('',undefined);assert.equal(state.bp.pickedSlot,picked);assert.equal(state.bp.bans.length,2);
  for(const p of [a,b])await play('/ready',{playerId:p.playerId,token:p.token,downloaded:true,ready:true,round:state.round});
  await ref('/start',{});state=await ref('',undefined);assert.equal(state.status,'countdown');
  // Cancelled countdown must not consume either a played round or its BP.
  await ref('/cancel',{});state=await ref('',undefined);assert.equal(state.bp.pickedSlot,picked);assert.equal(state.roundNumber,1);
  for(const p of [a,b])await play('/ready',{playerId:p.playerId,token:p.token,downloaded:true,ready:true,round:state.round});
  const started=await ref('/start',{});
  while(Date.now()<started.startAt+400)await sleep(150);
  state=await ref('',undefined);assert.equal(state.status,'playing');
  for(const p of [a,b])await play('/score',{playerId:p.playerId,token:p.token,round:state.round,startAt:state.startAt,acc:99,score:999000});
  state=(await ref('/finish',{})).room;assert.equal(state.roundHistory[0].bp.pickedSlot,picked);
  const second=(await ref('/bp/open',{candidates})).room;assert.equal(second.bp.roundNumber,2);assert.equal(second.bpLog[0].pickedSlot,picked);
  await ban(a,0,409);await ban(a,1,200,second.bp.id);
  await play('/leave',{playerId:b.playerId,token:b.token});
  state=await ref('',undefined);assert.equal(state.bp,null);assert.equal(state.chart,null);assert.equal(state.bpLog.at(-1).outcome,'cancelled');
  const newB=await play('/join',{name:'B2',bpCapable:true});assert.ok(newB.playerId);
  state=(await ref('/bp/open',{candidates})).room;assert.equal(state.bp.roundNumber,2);
  await ref('/bp/cancel',{bpId:state.bp.id,reason:'测试取消'});assert.equal((await ref('',undefined)).bpLog.at(-1).reason,'测试取消');
});
