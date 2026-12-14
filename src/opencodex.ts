import {existsSync,readFileSync} from 'node:fs';
import {getDefaultConfig,saveConfig} from '../node_modules/@bitkyc08/opencodex/src/config';
import {startServer} from '../node_modules/@bitkyc08/opencodex/src/server';
const MAX_REQUEST_BYTES = Number(process.env.MAX_REQUEST_BYTES ?? 536870912);
if (!Number.isSafeInteger(MAX_REQUEST_BYTES) || MAX_REQUEST_BYTES <= 0) throw new Error('Invalid MAX_REQUEST_BYTES');
if (!existsSync(`${process.env.OPENCODEX_HOME}/config.json`)) {
  const config=getDefaultConfig();
  config.maxInboundBodyBytes=MAX_REQUEST_BYTES;
  // An active stream retains part of its reservation until it finishes.
  config.maxConcurrentInboundBodyBytes=2 * 1024 ** 3;
  config.hostname='127.0.0.1';
  config.unauthenticatedLoopbackListener={enabled:true,port:10101};
  // One deployment belongs to one person; their clients share this account pool.
  // Existing deployments switch through the management API, preserving live state.
  config.providers.openai.codexAccountMode=process.env.CLIENT_AUTH_MODE === 'forward' ? 'direct' : 'pool';
  config.providers.openai.authMode='forward';
  config.clientIntegrations={codex:false,claude:false,gemini:false};
  config.codexAutoStart=false;
  config.codexShimAutoRestore=false;
  config.websockets=false;
  saveConfig(config);
}
process.env.OPENCODEX_ADMIN_AUTH_TOKEN=readFileSync('/run/secrets/admin-key','utf8').trim();
process.env.OPENCODEX_API_AUTH_TOKEN=readFileSync('/run/secrets/gateway-key','utf8').trim();
const server=startServer(10100);
process.on('SIGTERM',()=>{server.stop(true);process.exit(0);});
