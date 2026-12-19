'use strict';
const C=require('./competition-core');
const path=require('node:path');
const fs=require('node:fs');
const dataDir=path.resolve(process.env.DATA_DIR||path.join(__dirname,'data'));
const file=path.join(dataDir,'referees.json');
const command=process.argv[2], username=process.argv[3];
try{
  if(command==='add'){
    const password=fs.readFileSync(0,'utf8').replace(/\r?\n$/,'');
    C.addReferee(file,username,password);
    console.log('已创建独立裁判账号：'+username);
  }else if(command==='list'){
    console.log('admin（原 .env 管理密码）');
    for(const a of C.readJSON(file,{accounts:[]}).accounts)console.log(a.username);
  }else{
    console.error('用法：node manage-referees.js add <username> （从标准输入读取密码）或 list');
    process.exitCode=1;
  }
}catch(e){console.error(e.message);process.exitCode=1;}
