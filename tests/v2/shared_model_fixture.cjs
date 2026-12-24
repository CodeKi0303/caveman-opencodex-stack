// Isolated integration fixture. No request content or credentials are logged.
'use strict';
const fs = require('node:fs');
const lookup = new Map(['alice','bob'].map(name =>
  ['Bearer ' + fs.readFileSync('/fixture/' + name, 'utf8').trim(), name]));
const models = ['lab-code','lab-chat'];
const totals = Object.fromEntries(['alice','bob','public'].map(k => [k,{catalog:0,completion:0}]));
let rejected=0;
const send=(res,status,data)=>{
  res.writeHead(status,{'content-type':'application/json'});
  res.end(JSON.stringify(data));
};
const app=(req,res)=>{
  if(req.url==='/counters') return send(res,200,{totals,rejected});
  const name = !req.headers.authorization ? 'public' : lookup.get(req.headers.authorization);
  if(!name || ['chatgpt-account-id','x-caveman-gateway-key','cookie'].some(k=>req.headers[k])) {
    rejected++; return send(res,401,{error:'unknown credential'});
  }
  if(req.url==='/v1/models' && req.method==='GET') {
    totals[name].catalog++;
    return send(res,200,{object:'list',data:models.map(id => ({id,object:'model',owned_by:'fixture'}))});
  }
  if(!['/v1/chat/completions','/v1/responses'].includes(req.url) || req.method!=='POST') return send(res,404,{});
  let body='';
  req.setEncoding('utf8');
  req.on('data',c=>{body+=c;if(body.length>1024*1024)req.destroy()});
  req.on('end',()=>{
    let input;
    try{input=JSON.parse(body)}catch{return send(res,400,{})}
    if(!models.includes(input.model))return send(res,404,{});
    totals[name].completion++;
    const item={id:'chatcmpl-lab',created:Math.floor(Date.now()/1000),model:input.model};
    const sum=body.match(/Compute (\d{3}) plus (\d{3})/);
    const answer=sum ? String(Number(sum[1])+Number(sum[2])) :
      body.match(/CVM_[0-9a-f]{20}/)?.[0] || 'LAB_OK';
    if(req.url==='/v1/responses') {
      const message={id:'msg_lab',type:'message',role:'assistant',status:'completed',
        content:[{type:'output_text',text:answer,annotations:[]}]};
      const result={id:'resp_lab',object:'response',created_at:item.created,model:item.model,status:'completed',
        output:[message],usage:{input_tokens:10,output_tokens:1,total_tokens:11}};
      if(!input.stream)return send(res,200,result);
      res.writeHead(200,{'content-type':'text/event-stream'});
      let sequence=0;
      function emit(type,payload) {
        res.write('event: '+type+'\ndata: '+JSON.stringify({type,sequence_number:sequence++,...payload})+'\n\n');
      }
      const meta={output_index:0,item_id:message.id,content_index:0};
      emit('response.created',{response:{...result,status:'in_progress',output:[]}});
      emit('response.output_item.added',{output_index:0,item:{...message,status:'in_progress',content:[]}});
      emit('response.content_part.added',{...meta,part:{...message.content[0],text:''}});
      emit('response.output_text.delta',{...meta,delta:answer});
      emit('response.output_text.done',{...meta,text:answer});
      emit('response.content_part.done',{...meta,part:message.content[0]});
      emit('response.output_item.done',{output_index:0,item:message});
      emit('response.completed',{response:result});res.end();return;
    }
    if(input.stream){
      res.writeHead(200,{'content-type':'text/event-stream'});
      const chunk=(delta,end=null)=>res.write('data: '+JSON.stringify({...item,object:'chat.completion.chunk',
        choices:[{index:0,delta,finish_reason:end}]})+'\n\n');
      chunk({role:'assistant',content:answer});chunk({},'stop');res.end('data: [DONE]\n\n');
    }else send(res,200,{...item,object:'chat.completion',choices:[{index:0,message:{role:'assistant',content:answer},finish_reason:'stop'}],
      usage:{prompt_tokens:10,completion_tokens:1,total_tokens:11}});
  });
};
require('node:http').createServer(app).listen(8060);
require('node:https').createServer({key:fs.readFileSync('/fixture/fixture.key'),
  cert:fs.readFileSync('/fixture/fixture.crt')},app).listen(8061);
