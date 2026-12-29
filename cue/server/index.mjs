import { createServer } from 'node:http'
import { createServer as createSecureServer } from 'node:https'
import { createReadStream, existsSync, statSync } from 'node:fs'
import { resolve, extname, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createNetworkHandler, getNetworkInfo } from './network.mjs'
import { ensureLocalTLS } from './tls.mjs'
import { attachLocalSpeech, localSpeechConfig } from './localSpeech.mjs'

const root = resolve(fileURLToPath(new URL('../dist', import.meta.url)))
const portArgument = process.argv.indexOf('--port')
const port = Number(portArgument >= 0 ? process.argv[portArgument + 1] : process.env.PORT || 5173)
const securePort = port + 270
const network = getNetworkInfo(port)
const tls = ensureLocalTLS(resolve(root, '../.cue-tls'), network.urls.map(url => new URL(url).hostname), network.hostname)
const speechConfig = localSpeechConfig(resolve(root, '..'))
const api = createNetworkHandler({ securePort, httpPort: port, publicCertificate: tls.publicCertificate, fingerprint: tls.fingerprint, localSpeech: speechConfig.available })
const mime = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.svg': 'image/svg+xml', '.json': 'application/json', '.woff2': 'font/woff2', '.woff': 'font/woff', '.png': 'image/png', '.webmanifest': 'application/manifest+json' }

if (!existsSync(resolve(root, 'index.html'))) {
  console.error('Build Cue first with npm run build.')
  process.exit(1)
}

const handler = (request, response) => {
  const host = (request.headers.host || '').split(':')[0].toLowerCase()
  const ownHosts = new Set(['localhost', '127.0.0.1', getNetworkInfo(port).hostname.toLowerCase(), ...getNetworkInfo(port).urls.map(url => new URL(url).hostname)])
  if (!ownHosts.has(host)) { response.writeHead(403); response.end('Open Cue using its local network address.'); return }
  void api(request, response, () => {
    if (!['GET', 'HEAD'].includes(request.method || '')) { response.writeHead(405); response.end(); return }
    let pathname
    try { pathname = decodeURIComponent(new URL(request.url || '/', 'http://localhost').pathname) }
    catch { response.writeHead(400); response.end(); return }
    if (pathname.includes('\0')) { response.writeHead(400); response.end(); return }
    let path = resolve(root, `.${pathname}`)
    if (path !== root && !path.startsWith(`${root}${sep}`)) { response.writeHead(403); response.end(); return }
    if (pathname === '/' || pathname === '/voice-setup' || /^\/receive\/[A-Za-z0-9_-]+$/.test(pathname)) path = resolve(root, 'index.html')
    if (!existsSync(path) || !statSync(path).isFile()) { response.writeHead(404); response.end('Not found'); return }
    const stats = statSync(path)
    response.writeHead(200, {
      'Content-Type': mime[extname(path)] || 'application/octet-stream',
      'Content-Length': stats.size,
      'Cache-Control': pathname.startsWith('/assets/') ? 'public, max-age=31536000, immutable' : 'no-cache',
      'X-Content-Type-Options': 'nosniff',
      'Referrer-Policy': 'no-referrer',
      'Content-Security-Policy': `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; font-src 'self'; script-src 'self'; connect-src 'self' ws://${request.headers.host} wss://${request.headers.host}; frame-ancestors 'none'`,
    })
    if (request.method === 'HEAD') response.end()
    else createReadStream(path).pipe(response)
  })
}
const server = createServer(handler)
const secureServer = createSecureServer({ key: tls.key, cert: tls.cert }, handler)
attachLocalSpeech([server, secureServer], speechConfig)

server.listen(port, '0.0.0.0', () => {
  console.log(`Cue is ready at http://127.0.0.1:${port}`)
  for (const url of getNetworkInfo(port).urls) console.log(`On your network: ${url}`)
})
server.on('error', error => { console.error(error.message); process.exitCode = 1 })
secureServer.listen(securePort, '0.0.0.0', () => console.log(`Secure phone voice: ${getNetworkInfo(securePort, 'https').urls.join(', ')}`))
secureServer.on('error', error => { console.error(`HTTPS: ${error.message}`); process.exitCode = 1 })
