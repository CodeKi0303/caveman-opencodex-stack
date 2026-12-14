// An isolated model-provider fixture. Never persist headers or request bodies.
Bun.serve({ hostname: '127.0.0.1', port: 10100, fetch: () => new Response('fixture') });
Bun.serve({
  hostname: '127.0.0.1', port: 10101,
  async fetch(req) {
    const path = new URL(req.url).pathname;
    if (req.headers.has('authorization') || req.headers.has('x-caveman-gateway-key') ||
        req.headers.has('chatgpt-account-id')) return new Response(null, {status: 403});
    if (path === '/v1/models') return new Response(Bun.file('/tmp/models.json'),{headers:{'content-type':'application/json'}});
    if (path === '/v1/messages' || path === '/v1/images/generations') return Response.json({path});
    if (path !== '/v1/responses') return new Response(null,{status:404});
    const data = await req.json();
    if (data.model !== 'synthetic') {
      const id='resp_test';
      const message={id:'message_test', type:'message', role:'assistant', status:'completed',
        content:[{type:'output_text',text:'CAVEMAN_SMOKE_OK',annotations:[]}]};
      const events = [
        {type:'response.created', response:{id, status:'in_progress',output:[]}},
        {type:'response.output_item.added',output_index:0,item:{...message,status:'in_progress',content:[]}},
        {type:'response.output_text.delta',item_id:message.id,output_index:0,content_index:0,delta:'CAVEMAN_SMOKE_OK'},
        {type:'response.output_item.done',output_index:0,item:message},
        {type:'response.completed',response:{id,status:'completed',output:[message],
          usage:{input_tokens:1,output_tokens:1,total_tokens:2}}}
      ];
      return new Response(events.map((event,sequence_number)=>'event: '+event.type+'\ndata: '+
        JSON.stringify({...event, sequence_number})+'\n\n').join(''),
        {headers:{'content-type':'text/event-stream'}});
    }
    const output = data.input.find(x => x.type === 'function_call_output')?.output || '';
    const meta = {bytes:output.length, handle:output.match(/ccr_[a-f0-9]{32}/)?.[0]};
    const stream = new ReadableStream({async start(controller) {
      controller.enqueue(new TextEncoder().encode('data: ' + JSON.stringify(meta) + '\n\n'));
      await Bun.sleep(50);
      controller.enqueue(new TextEncoder().encode('data: [DONE]\n\n'));
      controller.close();
    }});
    return new Response(stream,{headers:{'content-type':'text/event-stream','cache-control':'no-cache'}});
  }
});
