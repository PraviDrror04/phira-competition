'use strict';
// Offline routing-only adapter: not Express/multer/ws. Never import in production.
// It allows testing the unchanged route handlers via real loopback HTTP
// when the original npm dependencies are unavailable. Multipart and WS are NOT emulated.
const Module=require('node:module'),{EventEmitter}=require('node:events'),fs=require('node:fs'),path=require('node:path');
const initial=Module._load;
function express(){
  const middleware=[],routes=[];
  const app=async(req,res)=>{
    const url=new URL(req.url,'http://localhost');
    req.query=Object.fromEntries(url.searchParams);req.params={};req.ip=req.socket.remoteAddress;req.protocol='http';
    req.get=k=>req.headers[k.toLowerCase()];
    res.status=n=>{res.statusCode=n;return res;};
    res.json=data=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify(data));};
    const chunks=[];for await(const part of req)chunks.push(part);
    try{req.body=chunks.length?JSON.parse(Buffer.concat(chunks).toString()):{};}catch{req.body={};}
    let selected;
    for(const route of routes){
      if(route.method!==req.method)continue;
      const parts=url.pathname.split('/'),wanted=route.path.split('/');
      if(parts.length!==wanted.length)continue;
      const params={};let same=true;
      for(let i=0;i<parts.length;i++){if(wanted[i].startsWith(':'))params[wanted[i].slice(1)]=decodeURIComponent(parts[i]);else if(wanted[i]!==parts[i]){same=false;break;}}
      if(same){selected=route;req.params=params;break;}
    }
    const functions=[...middleware,...(selected?.handlers||[])];let i=0;
    const next=err=>{
      if(err){res.status(500).json({error:String(err.message)});return;}
      if(res.writableEnded)return;
      const f=functions[i++];
      if(!f){res.status(404).json({error:'not found'});return;}
      try{const result=f(req,res,next);if(result?.then)result.catch(next);}catch(e){next(e);}
    };next();
  };
  app.disable=()=>{};app.use=f=>middleware.push(f);
  for(const method of ['get','post','delete'])app[method]=(path,...handlers)=>routes.push({method:method.toUpperCase(),path,handlers});
  return app;
}
express.json=()=> (_req,_res,next)=>next();
express.static=dir=>(req,res,next)=>{
  if(req.method!=='GET')return next();
  const pathname=new URL(req.url,'http://localhost').pathname;
  const rel=pathname==='/'?'index.html':pathname.slice(1);
  if(rel.includes('/')||rel.includes('..'))return next();
  const target=path.join(dir,rel);
  if(!fs.existsSync(target)||!fs.statSync(target).isFile())return next();
  res.end(fs.readFileSync(target));
};
function multer(){return{single:()=> (_req,_res,next)=>next(Error('multipart unavailable in offline routing adapter'))};}
multer.diskStorage=o=>o;multer.memoryStorage=()=>({});
class WebSocketServer extends EventEmitter{constructor(){super();this.clients=new Set();}}
Module._load=function(id,...args){if(id==='express')return express;if(id==='multer')return multer;if(id==='ws')return{WebSocketServer};return initial.apply(this,[id,...args]);};
