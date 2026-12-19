'use strict';
// 沉彩杯：每轮六张候选谱，两名选手各禁一张，裁判触发服务端均匀随机抽取。
const crypto = require('node:crypto');
const fail = (message, status=409) => Object.assign(new Error(message), {status});
const chartKey = c => c && String(c.source)+':'+String(c.id);
function publicChart(c) {
  return {source:c.source,id:c.id,name:c.name,level:c.level??null,charter:c.charter??null};
}
function view(bp) {
  if (!bp) return null;
  return {...bp,candidates:bp.candidates.map(publicChart),players:bp.players.map(p=>({...p})),bans:bp.bans.map(b=>({...b}))};
}
function participantsMatch(room) {
  return !!room.bp && room.players.size===2 && room.bp.players.every(p=>room.players.has(p.id));
}
function archive(room,outcome,reason='') {
  if (!room.bp) return;
  (room.bpLog??=[]).push({...view(room.bp),outcome,reason,archivedAt:Date.now()});
  room.bp=null;
}
function checkOpen(room) {
  if (!room.bpMode) throw fail('该房间未启用沉彩杯 BP',400);
  if (!['waiting','finished'].includes(room.status)) throw fail('比赛进行中，不能开启 BP');
  if (room.players.size!==2) throw fail('需要两位选手入房才能开启 BP');
  if (room.status==='waiting' && room.bp) throw fail('当前 BP 尚未结束或本轮已抽取');
}
function open(room,charts) {
  checkOpen(room);
  if (!Array.isArray(charts)||charts.length!==6||charts.some(c=>!c||!c.id||!c.downloadUrl)||new Set(charts.map(chartKey)).size!==6)
    throw fail('必须选择六张不同且可下载的谱面',400);
  archive(room,'completed');
  room.bp={id:crypto.randomUUID(),roundNumber:room.playedRounds+1,status:'banning',
    candidates:charts,players:[...room.players.values()].map(p=>({id:p.id,name:p.name})),
    bans:[],pickedSlot:null,openedAt:Date.now(),drawnAt:null};
  room.chart=null;
  return room.bp;
}
function ban(room,playerId,bpId,slot) {
  const bp=room.bp;
  if (!room.bpMode||!bp||bp.id!==bpId||room.status!=='waiting'||!participantsMatch(room))
    throw fail('BP 已变化，请重新同步');
  if(!Number.isInteger(slot)||slot<0||slot>=6)throw fail('候选谱面无效',400);
  if(!bp.players.some(p=>p.id===playerId))throw fail('你不是本轮 BP 选手',403);
  const own=bp.bans.find(b=>b.playerId===playerId);
  // 重发同一操作可安全确认；不能在事后修改禁选。
  if(own){
    if(own.slot===slot)return bp;
    throw fail('每位选手只允许禁一张谱面');
  }
  if(bp.status!=='banning')throw fail('当前不能禁谱');
  if(bp.bans.some(b=>b.slot===slot))throw fail('该谱面已被对手禁用，请另选');
  bp.bans.push({playerId,slot,at:Date.now()});
  if(bp.bans.length===2)bp.status='awaiting_draw';
  return bp;
}
function draw(room,bpId) {
  const bp=room.bp;
  if(!room.bpMode||!bp||bp.id!==bpId||room.status!=='waiting'||!participantsMatch(room))
    throw fail('BP 已变化，请重新同步');
  if(bp.status==='drawn')return {chart:bp.candidates[bp.pickedSlot],duplicate:true};
  if(bp.status!=='awaiting_draw'||bp.bans.length!==2)throw fail('两位选手都禁谱后才能抽取');
  const remaining=bp.candidates.map((_,slot)=>slot).filter(slot=>!bp.bans.some(b=>b.slot===slot));
  if(remaining.length!==4)throw fail('BP 候选状态异常');
  bp.pickedSlot=remaining[crypto.randomInt(remaining.length)];
  bp.status='drawn';bp.drawnAt=Date.now();
  return {chart:bp.candidates[bp.pickedSlot],duplicate:false};
}
function canStart(room) {
  return !room.bpMode||Boolean(room.bp?.status==='drawn'&&participantsMatch(room)&&room.chart&&
    chartKey(room.chart)===chartKey(room.bp.candidates[room.bp.pickedSlot]));
}
module.exports={fail,chartKey,view,participantsMatch,archive,checkOpen,open,ban,draw,canStart};
