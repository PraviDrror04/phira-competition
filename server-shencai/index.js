'use strict';

/**
 * Phira 比赛房间服务端
 * - 裁判创房 / 选谱（官方谱面 or 本地上传）/ 开始比赛 / 结算
 * - 玩家输入房间码加入，下载谱面后 ready
 * - 全体就绪 → 统一 10s 倒计时 → 开始
 * - 结束后汇总所有玩家 acc / score 排名
 */

const express = require('express');
const http = require('http');
const path = require('path');
const fs = require('fs');
const crypto = require('crypto');
const multer = require('multer');
const { WebSocketServer } = require('ws');
const C = require('./competition-core');
const BP = require('./bp-core');

const PORT = Number(process.env.PORT || 3000);
// 生产环境由 systemd EnvironmentFile=/opt/phira-competition/.env 注入；仓库内不保留真实密码
const REFEREE_PASSWORD = process.env.REFEREE_PASSWORD || 'CHANGE_ME_BEFORE_RUN';
const PHIRA_API = process.env.PHIRA_API || 'https://phira.5wyxi.com';
const COUNTDOWN_MS = Math.max(10000, Math.min(60000, Number(process.env.COUNTDOWN_MS) || 10000));
const PREP_MS = 2000;
const SESSION_MS = 12 * 60 * 60 * 1000;
const PUBLIC_URL = process.env.PUBLIC_URL || '';

const DATA_DIR = path.resolve(process.env.DATA_DIR || path.join(__dirname, 'data'));
const ROOMS_FILE = path.join(DATA_DIR, 'competition-rooms-v2.json');
const ACCOUNTS_FILE = path.join(DATA_DIR, 'referees.json');
const UPLOAD_DIR = path.join(DATA_DIR, 'uploads');
fs.mkdirSync(UPLOAD_DIR, { recursive: true });

// ---------------------------------------------------------------- 数据

/** @type {Map<string, Room>} */
const rooms = C.loadRooms(ROOMS_FILE);
const saveRooms = () => C.saveRooms(ROOMS_FILE, rooms);
if(rooms.size)saveRooms();
/** @type {Map<string, {id:string,name:string,ext:string,size:number,path:string,createdAt:number}>} */
const uploads = new Map();

// 上传记录落盘（<文件>.json 旁挂），服务重启后仍能选到之前传的谱面
function saveUploadMeta(up) {
  try {
    fs.writeFileSync(`${up.path}.json`, JSON.stringify({ name: up.name, ext: up.ext, createdAt: up.createdAt, owner: up.owner || null }));
  } catch (e) {
    console.warn('[phira-competition] save upload meta failed:', e.message);
  }
}

function loadUploadsFromDisk() {
  let names = [];
  try {
    names = fs.readdirSync(UPLOAD_DIR);
  } catch {
    return;
  }
  for (const name of names) {
    const ext = path.extname(name).toLowerCase();
    if (ext !== '.zip' && ext !== '.pez') continue;
    const full = path.join(UPLOAD_DIR, name);
    let st;
    try {
      st = fs.statSync(full);
    } catch {
      continue;
    }
    const id = path.basename(name, ext);
    let meta = {};
    try {
      meta = JSON.parse(fs.readFileSync(`${full}.json`, 'utf8'));
    } catch {}
    const createdAt = Number(meta.createdAt) || st.mtimeMs;
    uploads.set(id, {
      id,
      name: meta.name || id,
      ext: meta.ext || ext,
      size: st.size,
      path: full,
      createdAt,
      owner: meta.owner || null,
    });
  }
  if (uploads.size) console.log(`[phira-competition] restored ${uploads.size} uploaded chart(s)`);
}

loadUploadsFromDisk();
const refereeTokens = new Map();
const loginAttempts = new Map();
function sessionFor(token) {
  const session = refereeTokens.get(token);
  if (!session || session.expires <= Date.now()) return null;
  return session.referee;
}
function canOperate(room, referee) { return referee && room.refereeId === referee.id; }
/** @type {Map<string, Set<import('ws').WebSocket>>} */
const refereeSockets = new Map();

const chartCache = new Map();

const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';

function genCode() {
  for (;;) {
    const code = Array.from({ length: 6 }, () => CODE_ALPHABET[crypto.randomInt(CODE_ALPHABET.length)]).join('');
    if (!rooms.has(code)) return code;
  }
}

function randToken() {
  return crypto.randomBytes(16).toString('hex');
}

function createRoom(referee, title, bpMode = false) {
  const code = genCode();
  const room = {
    code,
    refereeId: referee.id,
    title: C.clean(title, 80) || '比赛 ' + code,
    playedRounds: 0,
    history: [],
    createdAt: Date.now(),
    status: 'waiting',
    round: 0,
    chart: null,
    bpMode, bp: null, bpLog: [],
    players: new Map(),
    startAt: 0,
    countdownMs: COUNTDOWN_MS,
    startTimer: null,
  };
  rooms.set(code, room);
  return room;
}

function computeResults(room) { return C.results(room); }
function roomState(room, admin = false, includeHistory = false) {
  return C.roomState(room, {admin, includeHistory});
}
function tickRoom(room) {
  if (!C.beginRound(room)) return false;
  if (room.startTimer) clearTimeout(room.startTimer);
  room.startTimer = null;
  saveRooms();
  broadcast(room.code, { type: 'start', startAt: room.startAt, serverTime: Date.now() });
  pushState(room, false);
  return true;
}

function broadcast(code, msg) {
  const room = rooms.get(code);
  if (!room) return;
  const data = JSON.stringify(msg);
  for (const p of room.players.values()) {
    if (p.ws && p.ws.readyState === 1) p.ws.send(data);
  }
  const set = refereeSockets.get(code);
  if (set) {
    for (const ws of set) {
      if (ws.readyState === 1) ws.send(msg.type === 'state' ? JSON.stringify({type:'state',room:roomState(room,true)}) : data);
    }
  }
}

function pushState(room, persist = true) {
  if (persist) saveRooms();
  broadcast(room.code, { type: 'state', room: roomState(room) });
}

// ---------------------------------------------------------------- 应用

const app = express();
app.disable('x-powered-by');
app.use((req,res,next)=>{res.setHeader('Cache-Control','no-store');res.setHeader('X-Content-Type-Options','nosniff');next();});
app.use(express.json({ limit: '2mb' }));
app.use(express.static(path.join(__dirname, 'public')));

// 谱面包：.zip 与 .pez 都是 zip 容器，内容格式一致，按原扩展名保存，
// 下载时再把同一个扩展名还给客户端（客户端按内容解压，不依赖扩展名）。
const CHART_PKG_EXT = /\.(zip|pez)$/i;

const storage = multer.diskStorage({
  destination: (_req, _file, cb) => cb(null, UPLOAD_DIR),
  filename: (_req, file, cb) => {
    const ext = /\.pez$/i.test(file.originalname || '') ? '.pez' : '.zip';
    cb(null, crypto.randomUUID() + ext);
  },
});
const upload = multer({
  storage,
  limits: { fileSize: 200 * 1024 * 1024 },
  fileFilter: (_req, file, cb) => {
    if (!CHART_PKG_EXT.test(file.originalname || '')) {
      return cb(new Error('只支持 .zip / .pez 谱面包'));
    }
    cb(null, true);
  },
});

function refereeAuth(req, res, next) {
  const token = req.get('x-referee-token') || req.query.refereeToken || (req.body && req.body.refereeToken);
  const referee = sessionFor(token);
  if (!referee) {
    return res.status(401).json({ error: '裁判身份校验失败，请重新登录' });
  }
  req.referee = referee;
  req.refereeSession = token;
  next();
}
function ownsRoom(req, res) {
  const room = getRoomOr404(req.params.code, res);
  if (!room) return null;
  if (!canOperate(room, req.referee)) {res.status(403).json({error:'无权管理此房间'});return null;}
  tickRoom(room);
  return room;
}
function ownsPack(req,res,next) {
  if (!req.referee.admin) return res.status(403).json({error:'资源包为全站共享，由管理员维护'});
  next();
}

function getRoomOr404(code, res) {
  const room = rooms.get(String(code || '').toUpperCase());
  if (!room) {
    res.status(404).json({ error: '房间不存在或已关闭' });
    return null;
  }
  return room;
}

function getPlayer(room, playerId, token) {
  const p = room.players.get(playerId);
  if (!p || typeof token !== 'string' || !C.equal(p.tokenHash, C.hash(token))) return null;
  C.touch(p);
  return p;
}

function baseUrl(req) {
  if (PUBLIC_URL) return PUBLIC_URL.replace(/\/$/, '');
  const proto = req.get('x-forwarded-proto') || req.protocol || 'http';
  const host = req.get('x-forwarded-host') || req.get('host');
  return `${proto}://${host}`;
}

// ---------------------------------------------------------------- 裁判 API

app.post('/api/referee/login', (req, res) => {
  const {username, password} = req.body || {};
  const key = req.ip + '|' + (C.clean(username,40) || 'admin');
  const attempt = loginAttempts.get(key);
  if (attempt && attempt.until > Date.now() && attempt.count >= 8) return res.status(429).json({error:'尝试过多，请稍后再试'});
  const referee = C.authenticate(ACCOUNTS_FILE, username, password, REFEREE_PASSWORD);
  if (!referee) {
    loginAttempts.set(key,{count:attempt && attempt.until>Date.now()?attempt.count+1:1,until:Date.now()+600000});
    return res.status(403).json({error:'账号或密码错误'});
  }
  loginAttempts.delete(key);
  const token = randToken();
  refereeTokens.set(token,{referee,expires:Date.now()+SESSION_MS});
  res.json({token,referee});
});
app.get('/api/referee/me',refereeAuth,(req,res)=>res.json({referee:req.referee}));
app.post('/api/referee/logout',refereeAuth,(req,res)=>{
  refereeTokens.delete(req.refereeSession);
  for(const sockets of refereeSockets.values())for(const ws of sockets)if(ws.refereeSession===req.refereeSession)ws.close(4003,'logged-out');
  res.json({ok:true});
});
app.post('/api/referee/rooms', refereeAuth, (req, res) => {
  const room = createRoom(req.referee,req.body?.title,req.body?.bpMode===true);
  saveRooms();
  res.json({ code: room.code, room: roomState(room,true) });
});
app.get('/api/referee/rooms', refereeAuth, (req, res) => {
  res.json({rooms:[...rooms.values()].filter(r=>canOperate(r,req.referee)).sort((a,b)=>b.createdAt-a.createdAt).map(r=>{
    tickRoom(r);
    const players=[...r.players.values()];
    return {code:r.code,title:r.title,bpMode:r.bpMode===true,status:r.status,roundNumber:C.roundNumber(r),players:players.length,online:players.filter(p=>C.online(p)===true).length,ready:players.filter(p=>p.ready).length,submitted:players.filter(p=>p.submitted).length,chart:r.chart?.name||null,createdAt:r.createdAt};
  })});
});
app.get('/api/referee/rooms/:code', refereeAuth, (req,res)=>{
  const room=ownsRoom(req,res);if(room)res.json(roomState(room,true));
});

// 官方谱与裁判所属本地谱的解析，普通选谱和 BP 共用。
async function resolveChart(req, spec) {
  const {source,chartId,uploadId,name}=spec||{};
  if(source==='phira'){
    const id=Number(chartId);
    if(!Number.isSafeInteger(id)||id<=0)throw BP.fail('谱面 ID 无效',400);
    const resp=await fetch(`${PHIRA_API}/chart/${id}`,{
      headers:{'User-Agent':'PhiraCompetition/1.0',Accept:'application/json'},signal:AbortSignal.timeout(15000)
    });
    if(!resp.ok)throw BP.fail('获取官方谱面失败: '+resp.status,502);
    const c=await resp.json();
    if(!c.id||typeof c.file!=='string'||!c.file)throw BP.fail('官方谱面缺少下载地址',502);
    return {source:'phira',id:c.id,name:c.name,level:c.level,difficulty:c.difficulty,charter:c.charter,composer:c.composer,illustration:c.illustration,fileUrl:c.file,downloadUrl:c.file};
  }
  if(source==='local'){
    const up=uploads.get(uploadId);
    if(!up||(up.owner&&up.owner!==req.referee.id))throw BP.fail('本地谱面不存在或不属于当前裁判',404);
    return {source:'local',id:uploadId,name:C.clean(name,80)||up.name,level:'本地谱面',difficulty:null,charter:'',composer:'',illustration:'',downloadUrl:`${baseUrl(req)}/api/chartfile/${uploadId}`,size:up.size};
  }
  throw BP.fail('未知的谱面来源',400);
}
function bpError(res,e){return res.status(e.status||500).json({error:e.status?e.message:'操作失败，请重试'});}
app.post('/api/referee/rooms/:code/chart', refereeAuth, async (req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(room.bpMode)return res.status(409).json({error:'沉彩杯房间必须先完成 BP'});
  if(!['waiting','finished'].includes(room.status))return res.status(409).json({error:'比赛进行中，无法更换谱面'});
  const expectedRound=room.round;
  try{
    const chart=await resolveChart(req,req.body);
    if(room.round!==expectedRound||!['waiting','finished'].includes(room.status))throw BP.fail('房间状态已变化，请重新选择');
    C.resetRoom(room);room.chart=chart;pushState(room);res.json({ok:true,chart});
  }catch(e){bpError(res,e);}
});
app.post('/api/referee/rooms/:code/bp/open',refereeAuth,async(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  try{
    BP.checkOpen(room);
    const specs=req.body?.candidates;
    if(!Array.isArray(specs)||specs.length!==6)throw BP.fail('请先配置六张候选谱面',400);
    const round=room.round,players=[...room.players.keys()],previous=room.bp?.id;
    const charts=await Promise.all(specs.map(s=>resolveChart(req,s)));
    if(room.round!==round||room.bp?.id!==previous||players.length!==room.players.size||players.some(id=>!room.players.has(id)))throw BP.fail('房间或选手已变化，请重新开启 BP');
    BP.open(room,charts);C.resetRoom(room);pushState(room);
    res.json({ok:true,room:roomState(room,true)});
  }catch(e){bpError(res,e);}
});
app.post('/api/rooms/:code/bp/ban',(req,res)=>{
  const room=getRoomOr404(req.params.code,res);if(!room)return;
  tickRoom(room);
  const d=req.body||{},p=getPlayer(room,d.playerId,d.token);
  if(!p)return res.status(403).json({error:'身份校验失败'});
  try{BP.ban(room,p.id,d.bpId,d.slot);pushState(room);res.json({ok:true,room:roomState(room)});}
  catch(e){bpError(res,e);}
});
app.post('/api/referee/rooms/:code/bp/draw',refereeAuth,(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  try{
    const result=BP.draw(room,req.body?.bpId);
    if(!result.duplicate){C.resetRoom(room);room.chart=result.chart;pushState(room);}
    res.json({ok:true,room:roomState(room,true)});
  }catch(e){bpError(res,e);}
});
app.post('/api/referee/rooms/:code/bp/cancel',refereeAuth,(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(!room.bpMode||room.status!=='waiting'||!room.bp||room.bp.id!==req.body?.bpId||room.bp.status==='drawn')
    return res.status(409).json({error:'只能取消尚未抽取的当前 BP'});
  const reason=C.clean(req.body?.reason,100);
  if(!reason)return res.status(400).json({error:'请填写取消原因'});
  BP.archive(room,'cancelled',reason);room.chart=null;C.resetRoom(room);pushState(room);
  res.json({ok:true,room:roomState(room,true)});
});
// 选手退出或被移出时，等待阶段取消失效的 BP；开赛后的历史不受影响。
function invalidateBpOnDeparture(room,p){
  if(!room.bpMode||!room.bp||!['waiting','countdown'].includes(room.status)||!room.bp.players.some(x=>x.id===p.id))return;
  if(room.startTimer)clearTimeout(room.startTimer);room.startTimer=null;
  BP.archive(room,'cancelled','选手离开：'+p.name);
  room.chart=null;C.resetRoom(room);
}

// 倒计时传播准备 + 统一 10 秒；真实轮次只在实际开始时计数。
app.post('/api/referee/rooms/:code/start', refereeAuth, (req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(room.status!=='waiting'||!room.chart)return res.status(409).json({error:'请先准备下一轮并选谱'});
  if(!BP.canStart(room))return res.status(409).json({error:'请先完成本轮 BP，且两位选手必须仍在房间'});
  const players=[...room.players.values()];
  if(!players.length)return res.status(409).json({error:'房间里还没有玩家'});
  if(req.body?.force!==true&&players.some(p=>!p.ready||!p.downloaded))return res.status(409).json({error:'还有选手未就绪'});
  room.status='countdown';room.round++;
  room.countdownMs=COUNTDOWN_MS;
  room.startAt=Date.now()+PREP_MS+COUNTDOWN_MS;
  pushState(room);
  broadcast(room.code,{type:'countdown',startAt:room.startAt,serverTime:Date.now(),countdownMs:COUNTDOWN_MS,prepareMs:PREP_MS});
  room.startTimer=setTimeout(()=>tickRoom(room),PREP_MS+COUNTDOWN_MS);
  res.json({ok:true,startAt:room.startAt,serverTime:Date.now()});
});
app.post('/api/referee/rooms/:code/cancel',refereeAuth,(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(room.status!=='countdown')return res.status(409).json({error:'没有可取消的倒计时'});
  if(room.startTimer)clearTimeout(room.startTimer);room.startTimer=null;
  C.resetRoom(room);pushState(room);
  res.json({ok:true,room:roomState(room,true)});
});
app.post('/api/referee/rooms/:code/finish',refereeAuth,(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(room.status!=='playing')return res.status(409).json({error:'本轮尚未开赛'});
  if(req.body?.force!==true&&[...room.players.values()].some(p=>!p.submitted))return res.status(409).json({error:'还有选手未提交成绩'});
  room.status='finished';C.snapshot(room);
  pushState(room);
  const results=computeResults(room);
  broadcast(room.code,{type:'finished',results,serverTime:Date.now()});
  res.json({ok:true,results,room:roomState(room,true)});
});
app.post('/api/referee/rooms/:code/reset',refereeAuth,(req,res)=>{
  const room=ownsRoom(req,res);if(!room)return;
  if(room.status==='playing')return res.status(409).json({error:'先结算本轮以保留历史成绩'});
  if(room.bpMode && room.status==='finished'){BP.archive(room,'completed');room.chart=null;}
  if(room.startTimer)clearTimeout(room.startTimer);room.startTimer=null;
  C.resetRoom(room);pushState(room);
  res.json({ok:true,room:roomState(room,true)});
});

app.post('/api/referee/rooms/:code/kick', refereeAuth, (req, res) => {
  const room = ownsRoom(req, res);
  if (!room) return;
  const { playerId } = req.body || {};
  const p = room.players.get(playerId);
  if (!p) return res.status(404).json({ error: '玩家不存在' });
  if (p.ws) {
    try {
      p.ws.close(4001, 'kicked');
    } catch {}
  }
  C.retainDeparture(room,p);
  invalidateBpOnDeparture(room,p);
  room.players.delete(playerId);
  pushState(room);
  res.json({ ok: true });
});

// 本地谱面上传（.zip / .pez 均可）
app.post(
  '/api/referee/upload',
  refereeAuth,
  (req, res, next) => {
    upload.single('file')(req, res, (err) => {
      if (err) {
        const msg = err.code === 'LIMIT_FILE_SIZE' ? '文件超过 200MB' : err.message || '上传失败';
        return res.status(400).json({ error: msg });
      }
      next();
    });
  },
  (req, res) => {
    if (!req.file) return res.status(400).json({ error: '未收到文件' });
    const ext = path.extname(req.file.filename).toLowerCase() || '.zip';
    const id = path.basename(req.file.filename, ext);
    const rawName = (req.body && req.body.name) || req.file.originalname || '本地谱面';
    const name = String(rawName).replace(CHART_PKG_EXT, '').slice(0, 80);
    uploads.set(id, {
      id,
      name,
      ext,
      size: req.file.size,
      path: req.file.path,
      createdAt: Date.now(),
      owner: req.referee.id,
    });
    saveUploadMeta(uploads.get(id));
    res.json({ uploadId: id, name, ext, size: req.file.size });
  },
);

app.get('/api/referee/uploads', refereeAuth, (req, res) => {
  res.json({
    uploads: [...uploads.values()]
      .filter(u=>!u.owner||u.owner===req.referee.id)
      .sort((a, b) => b.createdAt - a.createdAt)
      .map((u) => ({ uploadId: u.id, name: u.name, ext: u.ext || '.zip', size: u.size, createdAt: u.createdAt })),
  });
});

// ---------------------------------------------------------------- 谱面数据

app.get('/api/charts', async (req, res) => {
  const page = Math.max(1, Number(req.query.page) || 1);
  const search = String(req.query.search || '').trim();
  const key = `${page}|${search}`;
  const cached = chartCache.get(key);
  if (cached && Date.now() - cached.ts < 60_000) {
    return res.json(cached.data);
  }
  try {
    const url = new URL('/chart', PHIRA_API);
    url.searchParams.set('page', String(page));
    if (search) url.searchParams.set('search', search);
    const resp = await fetch(url, {
      headers: { 'User-Agent': 'PhiraCompetition/1.0', Accept: 'application/json' },
    });
    if (!resp.ok) throw new Error('官方 API ' + resp.status);
    const data = await resp.json();
    const slim = {
      count: data.count,
      page,
      results: (data.results || []).map((c) => ({
        id: c.id,
        name: c.name,
        level: c.level,
        difficulty: c.difficulty,
        charter: c.charter,
        composer: c.composer,
        illustration: c.illustration,
        ranked: c.ranked,
        reviewed: c.reviewed,
        file: c.file,
      })),
    };
    chartCache.set(key, { data: slim, ts: Date.now() });
    if (chartCache.size > 300) chartCache.delete(chartCache.keys().next().value);
    res.json(slim);
  } catch (e) {
    res.status(502).json({ error: '获取谱面列表失败: ' + e.message });
  }
});

app.get('/api/chartfile/:uploadId', (req, res) => {
  const up = uploads.get(req.params.uploadId);
  if (!up || !fs.existsSync(up.path)) return res.status(404).json({ error: '文件不存在' });
  const ext = up.ext || '.zip';
  res.setHeader('Content-Type', 'application/zip');
  res.setHeader('Content-Disposition', `attachment; filename*=UTF-8''${encodeURIComponent(up.name)}${ext}`);
  res.setHeader('Content-Length', String(up.size));
  fs.createReadStream(up.path).pipe(res);
});

// ---------------------------------------------------------------- 资源包（传输码）

// 资源包放在 data/respacks/<传输码>.zip，可选旁挂 <传输码>.zip.json {"name":"显示名"}。
// 客户端在「资源包 → 传输码」输入传输码即可下载并自动导入。
const RESPACK_DIR = path.join(DATA_DIR, 'respacks');
fs.mkdirSync(RESPACK_DIR, { recursive: true });

/** @type {Map<string, {code:string,name:string,size:number,path:string}>} */
const respacks = new Map();

function loadRespacks() {
  respacks.clear();
  let names = [];
  try {
    names = fs.readdirSync(RESPACK_DIR);
  } catch {
    return;
  }
  for (const name of names) {
    if (!/\.zip$/i.test(name)) continue;
    const code = path.basename(name, path.extname(name)).toUpperCase();
    if (!/^[A-Z0-9]{3,16}$/.test(code)) continue;
    const full = path.join(RESPACK_DIR, name);
    let st;
    try {
      st = fs.statSync(full);
    } catch {
      continue;
    }
    let meta = {};
    try {
      meta = JSON.parse(fs.readFileSync(`${full}.json`, 'utf8'));
    } catch {}
    respacks.set(code, { code, name: String(meta.name || code).slice(0, 60), size: st.size, path: full });
  }
  if (respacks.size) console.log(`[phira-competition] loaded ${respacks.size} resource pack(s)`);
}

loadRespacks();

function getRespack(code) {
  return respacks.get(String(code || '').trim().toUpperCase());
}

app.get('/api/respack/codes', (_req, res) => {
  res.json({ packs: [...respacks.values()].map((p) => ({ code: p.code, name: p.name, size: p.size })) });
});

app.get('/api/respack/:code', (req, res) => {
  const pack = getRespack(req.params.code);
  if (!pack) return res.status(404).json({ error: '传输码无效或资源包已下线' });
  res.json({ code: pack.code, name: pack.name, size: pack.size, downloadUrl: `${baseUrl(req)}/api/respack/${pack.code}/file` });
});

app.get('/api/respack/:code/file', (req, res) => {
  const pack = getRespack(req.params.code);
  if (!pack || !fs.existsSync(pack.path)) return res.status(404).json({ error: '传输码无效或资源包已下线' });
  res.setHeader('Content-Type', 'application/zip');
  res.setHeader('Content-Disposition', `attachment; filename*=UTF-8''${encodeURIComponent(pack.name)}.zip`);
  res.setHeader('Content-Length', String(pack.size));
  fs.createReadStream(pack.path).pipe(res);
});

// 上传 / 覆盖资源包（裁判权限）。不传 code 时自动生成。
const respackUpload = multer({ storage: multer.memoryStorage(), limits: { fileSize: 32 * 1024 * 1024 } });

app.post(
  '/api/respack/upload',
  refereeAuth,
  ownsPack,
  (req, res, next) => {
    respackUpload.single('file')(req, res, (err) => {
      if (err) {
        const msg = err.code === 'LIMIT_FILE_SIZE' ? '文件超过 32MB' : err.message || '上传失败';
        return res.status(400).json({ error: msg });
      }
      next();
    });
  },
  (req, res) => {
    if (!req.file) return res.status(400).json({ error: '未收到文件' });
    const buf = req.file.buffer;
    if (!buf || buf.length < 4 || buf[0] !== 0x50 || buf[1] !== 0x4b) {
      return res.status(400).json({ error: '不是有效的 zip 资源包' });
    }
    let code = String((req.body && req.body.code) || '')
      .trim()
      .toUpperCase();
    if (code && !/^[A-Z0-9]{3,16}$/.test(code)) {
      return res.status(400).json({ error: '传输码只能是 3-16 位字母或数字' });
    }
    if (!code) {
      do {
        code = 'PK' + crypto.randomBytes(2).toString('hex').toUpperCase();
      } while (respacks.has(code));
    }
    const file = path.join(RESPACK_DIR, `${code}.zip`);
    fs.writeFileSync(file, buf);
    const name = String((req.body && req.body.name) || code).slice(0, 60);
    try {
      fs.writeFileSync(`${file}.json`, JSON.stringify({ name }));
    } catch {}
    loadRespacks();
    res.json({ code, name, size: buf.length });
  },
);

app.delete('/api/respack/:code', refereeAuth, ownsPack, (req, res) => {
  const pack = getRespack(req.params.code);
  if (!pack) return res.status(404).json({ error: '传输码无效' });
  // 同步删除，保证紧接着的 loadRespacks() 看到的是删掉之后的状态
  try {
    fs.rmSync(pack.path, { force: true });
    fs.rmSync(`${pack.path}.json`, { force: true });
  } catch (e) {
    return res.status(500).json({ error: '删除失败: ' + e.message });
  }
  loadRespacks();
  res.json({ ok: true });
});

// ---------------------------------------------------------------- 玩家 API

app.post('/api/rooms/:code/join', (req, res) => {
  const room = getRoomOr404(req.params.code, res);
  if (!room) return;
  tickRoom(room);
  if (room.status === 'playing' || room.status === 'finished') {
    return res.status(409).json({ error: '比赛已开始，无法加入' });
  }
  if(room.bpMode&&req.body?.bpCapable!==true)return res.status(409).json({error:'此房间需要沉彩杯定制客户端'});
  if(room.bpMode&&(room.bp||room.status==='countdown'))return res.status(409).json({error:'本轮 BP 已锁定选手，请联系裁判'});
  const name = String((req.body && req.body.name) || '').trim().slice(0, 16);
  if (!name) return res.status(400).json({ error: '请输入昵称' });
  const sameName = [...room.players.values()].find((p) => p.name === name);
  if (sameName) {
    if (C.online(sameName) === true) {
      return res.status(409).json({ error: '该昵称已被占用' });
    }
    if (sameName.ws) {
      try {
        sameName.ws.close(4000, 'replaced');
      } catch {}
    }
    room.players.delete(sameName.id);
  }
  if (room.players.size >= (room.bpMode?2:32)) return res.status(409).json({ error: '房间已满' });

  const playerToken = randToken();
  const player = {
    id: crypto.randomUUID(),
    name,
    tokenHash: C.hash(playerToken),
    ready: false,
    downloaded: false,
    submitted: false,
    lastSeen: Date.now(),
    heartbeatSeen: false,
    phase: 'waiting',
    receivedBytes: 0,
    totalBytes: 0,
    acc: null,
    score: null,
    maxCombo: null,
    std: null,
    perfect: null,
    good: null,
    bad: null,
    miss: null,
    joinedAt: Date.now(),
    ws: null,
  };
  room.players.set(player.id, player);
  pushState(room);
  res.json({ playerId: player.id, token: playerToken, room: roomState(room) });
});

app.get('/api/rooms/:code/state', (req, res) => {
  const room = getRoomOr404(req.params.code, res);
  if (!room) return;
  tickRoom(room);
  res.json(roomState(room,false,req.query.includeHistory==='1'));
});

// 主动退出房间：玩家点返回时调用，避免下次同名加入被占用
app.post('/api/rooms/:code/leave', (req, res) => {
  const room = getRoomOr404(req.params.code, res);
  if (!room) return;
  tickRoom(room);
  const { playerId, token } = req.body || {};
  const p = getPlayer(room, playerId, token);
  if (!p) return res.json({ ok: true });
  if (p.ws) {
    try {
      p.ws.close(4000, 'left');
    } catch {}
  }
  C.retainDeparture(room,p);
  invalidateBpOnDeparture(room,p);
  room.players.delete(playerId);
  pushState(room);
  res.json({ ok: true });
});

app.post('/api/rooms/:code/ready',(req,res)=>{
  const room=getRoomOr404(req.params.code,res);if(!room)return;
  tickRoom(room);
  const d=req.body||{},p=getPlayer(room,d.playerId,d.token);
  if(!p)return res.status(403).json({error:'身份校验失败'});
  if(d.round!==undefined&&d.round!==room.round)return res.status(409).json({error:'轮次已切换'});
  if(room.status!=='waiting')return res.status(409).json({error:'比赛已锁定准备状态'});
  if(room.bpMode&&!BP.canStart(room))return res.status(409).json({error:'BP 尚未抽取谱面'});
  if(typeof d.downloaded==='boolean')p.downloaded=d.downloaded;
  if(typeof d.ready==='boolean')p.ready=d.ready&&p.downloaded;
  if(!p.downloaded)p.ready=false;
  if(!p.submitted)p.phase=p.ready?'ready':p.downloaded?'downloaded':'waiting';
  pushState(room);res.json({ok:true});
});
app.post('/api/rooms/:code/heartbeat',(req,res)=>{
  const room=getRoomOr404(req.params.code,res);if(!room)return;
  tickRoom(room);
  const d=req.body||{},p=getPlayer(room,d.playerId,d.token);
  if(!p)return res.status(403).json({error:'身份校验失败'});
  C.updateHeartbeat(p,room,d);
  // 高频心跳仅更新实时状态，成绩/选谱/开赛仍立即持久化。
  res.json({ok:true,serverTime:Date.now()});
});
app.post('/api/rooms/:code/score',(req,res)=>{
  const room=getRoomOr404(req.params.code,res);if(!room)return;
  tickRoom(room);
  const d=req.body||{},p=getPlayer(room,d.playerId,d.token);
  if(!p)return res.status(403).json({error:'身份校验失败'});
  const error=C.validateScore(room,p,d);
  if(error==='duplicate')return res.json({ok:true});
  if(error)return res.status(409).json({error});
  for(const field of C.RESULT_FIELDS)p[field]=d[field]??null;
  p.submitted=true;p.phase='submitted';
  C.snapshot(room);pushState(room);
  broadcast(room.code,{type:'score',playerId:p.id,name:p.name,acc:p.acc,score:p.score});
  res.json({ok:true});
});

// ---------------------------------------------------------------- WebSocket

const server = http.createServer(app);
const wss = new WebSocketServer({ server, path: '/ws' });

wss.on('connection', (ws, req) => {
  const url = new URL(req.url, 'http://localhost');
  const code = String(url.searchParams.get('code') || '').toUpperCase();
  const role = url.searchParams.get('role') || 'player';
  const room = rooms.get(code);
  if (!room) {
    ws.close(4004, 'room-not-found');
    return;
  }

  ws.isAlive = true;
  ws.on('pong', () => (ws.isAlive = true));

  if (role === 'referee') {
    const token = url.searchParams.get('token');
    const referee=sessionFor(token);
    if (!canOperate(room,referee)) {
      ws.close(4003, 'unauthorized');
      return;
    }
    let set = refereeSockets.get(code);
    if (!set) {
      set = new Set();
      refereeSockets.set(code, set);
    }
    ws.refereeSession=token;
    set.add(ws);
    ws.send(JSON.stringify({ type: 'state', room: roomState(room,true) }));
    ws.on('close', () => {
      set.delete(ws);
      if (set.size === 0) refereeSockets.delete(code);
    });
    return;
  }

  const playerId = url.searchParams.get('playerId');
  const token = url.searchParams.get('token');
  const player = getPlayer(room, playerId, token);
  if (!player) {
    ws.close(4003, 'unauthorized');
    return;
  }
  if(player.ws&&player.ws!==ws) player.ws.close(4000,'replaced');
  player.ws = ws;
  player.hadWebSocket = true;
  C.touch(player);
  ws.send(JSON.stringify({ type: 'state', room: roomState(room), serverTime: Date.now() }));
  if (room.status === 'countdown') {
    ws.send(JSON.stringify({ type: 'countdown', startAt: room.startAt, serverTime: Date.now(), countdownMs: room.countdownMs }));
  }
  pushState(room);

  ws.on('message', (raw) => {
    let msg;
    try {
      msg = JSON.parse(raw.toString());
    } catch {
      return;
    }
    if(room.players.get(player.id)!==player||player.ws!==ws)return;
    C.touch(player);
    if (msg.type === 'ping') {
      ws.send(JSON.stringify({ type: 'pong', t: msg.t, serverTime: Date.now() }));
    } else if (msg.type === 'ready') {
      if(room.status!=='waiting'||(msg.round!==undefined&&msg.round!==room.round)||(room.bpMode&&!BP.canStart(room)))return;
      if(typeof msg.downloaded==='boolean')player.downloaded=msg.downloaded;
      if(typeof msg.ready==='boolean')player.ready=msg.ready&&player.downloaded;
      if(!player.downloaded)player.ready=false;
      player.phase=player.ready?'ready':player.downloaded?'downloaded':'waiting';
      pushState(room);
    } else if (msg.type === 'chat') {
      const text = String(msg.text || '').slice(0, 100);
      if (text) broadcast(room.code, { type: 'chat', name: player.name, text, serverTime: Date.now() });
    }
  });

  ws.on('close', () => {
    if (player.ws === ws) {
      player.ws = null;
      C.touch(player);
      pushState(room);
    }
  });
});

const heartbeat = setInterval(() => {
  for (const ws of wss.clients) {
    if (ws.refereeSession&&!sessionFor(ws.refereeSession)){ws.close(4003,'session-expired');continue;}
    if (ws.isAlive === false) {
      ws.terminate();
      continue;
    }
    ws.isAlive = false;
    try {
      ws.ping();
    } catch {}
  }
}, 30_000);
wss.on('close', () => clearInterval(heartbeat));

// ---------------------------------------------------------------- 清理

// 房间及历史不自动过期；断线状态由认证心跳时间计算。
const roomTicker=setInterval(()=>{
  for(const room of rooms.values())try{tickRoom(room);}catch(e){console.error('[phira-competition] round tick failed:',e.message);}
},250);
const maintenance=setInterval(()=>{
  const now=Date.now();
  for(const [token,s] of refereeTokens)if(s.expires<=now)refereeTokens.delete(token);
  for(const [key,a] of loginAttempts)if(a.until<=now)loginAttempts.delete(key);
  for(const room of rooms.values()){
    if(refereeSockets.has(room.code))pushState(room,false);
  }
},4000);
roomTicker.unref();maintenance.unref();

app.get('/api/health', (_req, res) => {
  res.json({ ok: true, rooms: rooms.size, uptime: process.uptime(), version: '2.2.0-shencai', bpAvailable:true });
});

server.listen(PORT, process.env.HOST || '0.0.0.0', () => {
  console.log(`[phira-competition] listening on :${server.address().port}`);
});

for(const signal of ['SIGTERM','SIGINT'])process.on(signal,()=>{
  try{saveRooms();}catch(e){console.error('Failed to persist rooms:',e.message);process.exit(1);}
  process.exit(0);
});
