'use strict';
const fs=require('node:fs');
const path=require('node:path');
const crypto=require('node:crypto');
const BP=require('./bp-core');

const HEARTBEAT_MS=4000, ONLINE_TTL=16000;
const PHASES=new Set(['waiting','downloading','importing','download_failed','downloaded','ready','playing','returned','awaiting_confirmation','submitted']);
const RESULT_FIELDS=['acc','score','maxCombo','std','perfect','good','bad','miss'];
const hash=v=>crypto.createHash('sha256').update(v).digest('hex');
const equal=(a,b)=>typeof a==='string'&&typeof b==='string'&&a.length===b.length&&crypto.timingSafeEqual(Buffer.from(a),Buffer.from(b));
const clean=(v,n=100)=>typeof v==='string'?v.trim().slice(0,n):'';
function atomicJSON(file,value){
  fs.mkdirSync(path.dirname(file),{recursive:true});
  const tmp=file+'.tmp-'+crypto.randomBytes(8).toString('hex');
  fs.writeFileSync(tmp,JSON.stringify(value),{mode:0o600});
  fs.renameSync(tmp,file);
}
function readJSON(file,fallback){
  try{return JSON.parse(fs.readFileSync(file,'utf8'));}catch(e){if(e.code==='ENOENT')return fallback;throw e;}
}
function addReferee(file,username,password){
  username=clean(username,40);
  if(!/^[a-zA-Z0-9_.-]{3,40}$/.test(username)||['admin','__proto__','constructor','prototype'].includes(username))throw Error('账号应为 3-40 位字母、数字、._-，且不能使用保留名称');
  if(typeof password!=='string'||password.length<12||password.length>256)throw Error('密码需 12-256 字符');
  const data=readJSON(file,{accounts:[]});
  if(data.accounts.some(a=>a.username===username))throw Error('账号已存在');
  const salt=crypto.randomBytes(16).toString('hex');
  data.accounts.push({username,salt,hash:crypto.scryptSync(password,salt,64).toString('hex')});
  atomicJSON(file,data);
}
function authenticate(file,username,password,legacyPassword){
  if(typeof password!=='string'||password.length>256)return null;
  username=clean(username,40)||'admin';
  if(username==='admin')return legacyPassword&&legacyPassword!=='CHANGE_ME_BEFORE_RUN'&&equal(hash(password),hash(legacyPassword))?{id:'admin',username,admin:true}:null;
  const account=readJSON(file,{accounts:[]}).accounts.find(a=>a.username===username);
  const candidate=crypto.scryptSync(password,account?.salt||'0'.repeat(32),64).toString('hex');
  return account&&equal(account.hash,candidate)?{id:username,username,admin:false}:null;
}
function touch(p,now=Date.now()){p.lastSeen=now;}
function online(p,now=Date.now()){
  if(p.ws?.readyState===1)return true;
  if(Number.isFinite(p.lastSeen)&&now-p.lastSeen<=ONLINE_TTL)return true;
  return p.heartbeatSeen||p.hadWebSocket?false:null;
}
function updateHeartbeat(p,room,d,now=Date.now()){
  touch(p,now);p.heartbeatSeen=true;
  if(d.round!==room.round)return;
  if(PHASES.has(d.phase)){
    // 心跳只报告状态，不能改写服务器确认的准备标记。
    const phase=d.phase==='ready'||d.phase==='downloaded'||d.phase==='waiting'
      ? (p.ready?'ready':p.downloaded?'downloaded':'waiting'):d.phase;
    p.phase=p.submitted?'submitted':phase==='submitted'?'awaiting_confirmation':phase;
  }
  const clamp=x=>Number.isFinite(x)?Math.min(1e10,Math.max(0,x)):0;
  p.receivedBytes=clamp(d.receivedBytes);p.totalBytes=clamp(d.totalBytes);
}
function clearPlayer(p){
  p.ready=p.downloaded=p.submitted=false;
  p.phase='waiting';p.receivedBytes=p.totalBytes=0;
  for(const field of RESULT_FIELDS)p[field]=null;
}
function playerResult(p){return Object.fromEntries(['id','name','ready','downloaded','submitted',...RESULT_FIELDS].map(k=>[k,p[k]??null]));}
function playerView(p,admin=false,now=Date.now()){
  const value={...playerResult(p),online:online(p,now)};
  if(admin)Object.assign(value,{phase:p.submitted?'submitted':p.phase||'waiting',lastSeen:p.lastSeen??null,lastSeenSeconds:Number.isFinite(p.lastSeen)?Math.max(0,Math.floor((now-p.lastSeen)/1000)):null,receivedBytes:p.receivedBytes||0,totalBytes:p.totalBytes||0,heartbeatSeen:!!p.heartbeatSeen});
  return value;
}
function roundNumber(room){return ['waiting','countdown'].includes(room.status)?room.playedRounds+1:room.playedRounds;}
function snapshot(room){
  const record=room.history.at(-1);
  if(!record||record.roundNumber!==room.playedRounds||!['playing','finished'].includes(room.status))return;
  const saved=new Map(record.players.map(p=>[p.id,p]));
  for(const p of room.players.values()){
    if(saved.has(p.id))saved.set(p.id,{...playerResult(p),online:null});
  }
  record.players=[...saved.values()];
  record.status=room.status;
}
function retainDeparture(room,p){
  if(room.status==='playing'||room.status==='finished'){
    snapshot(room);
    const record=room.history.at(-1);
    const saved=record?.players.find(row=>row.id===p.id);
    if(saved)saved.left=true;
  }
}
function beginRound(room,now=Date.now()){
  if(room.status!=='countdown'||now<room.startAt)return false;
  room.status='playing';room.playedRounds++;
  room.history.push({roundNumber:room.playedRounds,chartName:room.chart?.name||'未命名谱面',status:'playing',startAt:room.startAt,...(room.bpMode&&room.bp?{bp:BP.view(room.bp)}:{}),players:[...room.players.values()].map(p=>({...playerResult(p),online:null}))});
  return true;
}
function resetRoom(room){
  room.status='waiting';room.startAt=0;room.round++;
  for(const p of room.players.values())clearPlayer(p);
}
function roomState(room,{admin=false,includeHistory=false,now=Date.now()}={}){
  const value={code:room.code,title:room.title,status:room.status,round:room.round,roundNumber:roundNumber(room),chart:room.chart,countdownMs:room.countdownMs,startAt:room.startAt,serverTime:now,players:[...room.players.values()].map(p=>playerView(p,admin,now)),heartbeatIntervalMs:HEARTBEAT_MS,historyAvailable:true,scoreRoundGuard:true,
    results:room.status==='finished'?results(room):null,bpMode:room.bpMode===true,bp:BP.view(room.bp)};
  if(admin&&room.bpMode)value.bpLog=room.bpLog||[];
  if(includeHistory||admin)value.roundHistory=room.history.map(r=>({...r,players:r.players.map(p=>({...p}))}));
  return value;
}
function results(room){
  const rows=room.status==='finished'&&room.history.at(-1)?.roundNumber===room.playedRounds?room.history.at(-1).players:[...room.players.values()].map(playerResult);
  return rows.filter(p=>p.submitted).sort((a,b)=>(b.score??0)-(a.score??0)||(b.acc??0)-(a.acc??0)).map((p,i)=>({...p,rank:i+1}));
}
function validateScore(room,p,d){
  if(d.round!==undefined||d.startAt!==undefined||p.heartbeatSeen){
    if(d.round!==room.round||d.startAt!==room.startAt)return '轮次已切换，不能提交旧成绩';
  }
  if(!Number.isFinite(d.score)||d.score<0||d.score>1e6||!Number.isFinite(d.acc)||d.acc<0||d.acc>100)return '分数或 ACC 范围无效';
  for(const k of RESULT_FIELDS.slice(2))if(d[k]!==undefined&&(!Number.isFinite(d[k])||d[k]<0||d[k]>1e8))return '判定数据无效';
  if(p.submitted)return p.score===d.score&&p.acc===d.acc?'duplicate':'该轮已经提交成绩';
  if(room.status!=='playing')return '当前不在比赛中';
  if(!p.ready)return '该轮未就绪';
  return null;
}
function saveRooms(file,rooms){
  atomicJSON(file,{version:1,rooms:[...rooms.values()].map(r=>({
    code:r.code,refereeId:r.refereeId,title:r.title,createdAt:r.createdAt,status:r.status,round:r.round,playedRounds:r.playedRounds,chart:r.chart,startAt:r.startAt,countdownMs:r.countdownMs,history:r.history,bpMode:r.bpMode===true,bp:r.bp||null,bpLog:r.bpLog||[],
    players:[...r.players.values()].map(({ws,token,...p})=>p),
  }))});
}
function loadRooms(file){
  const saved=readJSON(file,{rooms:[]});
  const rooms=new Map();
  for(const r of saved.rooms){
    r.players=new Map(r.players.map(p=>[p.id,{...p,ws:null,lastSeen:null,phase:p.submitted?'submitted':'waiting'}]));
    r.startTimer=null;
    r.bpMode=r.bpMode===true; r.bp=r.bpMode?(r.bp||null):null; r.bpLog=r.bpLog||[];
    // 重启后的等待房间保留；倒计时明确取消；已实际开赛轮次保存为中断结算。
    if(r.status==='countdown')resetRoom(r);
    else if(r.status==='playing'){
      r.status='finished';snapshot(r);
      const last=r.history.at(-1);if(last)last.interrupted=true;
    }
    rooms.set(r.code,r);
  }
  return rooms;
}
module.exports={HEARTBEAT_MS,ONLINE_TTL,RESULT_FIELDS,hash,equal,clean,atomicJSON,readJSON,addReferee,authenticate,touch,online,updateHeartbeat,clearPlayer,playerView,roundNumber,snapshot,retainDeparture,beginRound,resetRoom,roomState,results,validateScore,saveRooms,loadRooms};
