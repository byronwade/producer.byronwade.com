import { WebSocketServer } from 'ws'
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { getNetworkInfo } from './network.mjs'

export function localSpeechConfig(project) {
  const python = resolve(project, '.voice-runtime/Scripts/python.exe')
  const model = resolve(project, '.voice-models/vosk-model-small-en-us-0.15')
  const available = existsSync(python) && ['conf/model.conf', 'am/final.mdl', 'graph/HCLr.fst', 'graph/Gr.fst'].every(file => existsSync(resolve(model, file)))
  return { available, python, model, worker: resolve(project, 'server/voice_worker.py') }
}

export function attachLocalSpeech(servers, config) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: 128 * 1024 })
  const clients = new Set()
  for (const server of servers) server.on('upgrade', (request, socket, head) => {
    if (request.url !== '/api/listen') return
    const host = request.headers.host || ''
    const hostname = host.split(':')[0].toLowerCase()
    const own = new Set(['localhost', '127.0.0.1', getNetworkInfo(5173).hostname.toLowerCase(), ...getNetworkInfo(5173).urls.map(url => new URL(url).hostname)])
    const origin = `${request.socket.encrypted ? 'https' : 'http'}://${host}`
    if (request.url !== '/api/listen' || !config.available || clients.size >= 4 || !own.has(hostname) || request.headers.origin !== origin) {
      socket.write('HTTP/1.1 403 Forbidden\r\n\r\n'); socket.destroy(); return
    }
    sockets.handleUpgrade(request, socket, head, ws => sockets.emit('connection', ws))
  })
  sockets.on('connection', ws => {
    clients.add(ws)
    const worker = spawn(config.python, ['-u', config.worker, config.model], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] })
    let buffer = '', ending = false
    const send = value => { if (ws.readyState === ws.OPEN) ws.send(JSON.stringify(value)) }
    const finish = () => {
      if (ending) return
      ending = true; clients.delete(ws); worker.stdin.end()
      const timeout = setTimeout(() => { if (worker.exitCode === null) worker.kill() }, 2000)
      timeout.unref()
    }
    worker.stdout.on('data', data => {
      buffer += data.toString()
      let newline
      while ((newline = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, newline); buffer = buffer.slice(newline + 1)
        try { send(JSON.parse(line)) } catch { /* incomplete diagnostics are not speech */ }
      }
    })
    worker.stderr.on('data', () => {})
    worker.on('error', () => { send({ type: 'error', error: 'local-service' }); ws.close(); finish() })
    worker.on('exit', code => { if (!ending && code) send({ type: 'error', error: 'local-service' }); if (ws.readyState === ws.OPEN) ws.close(); finish() })
    worker.stdin.on('error', () => {})
    ws.on('message', (data, binary) => {
      if (!binary || ending) return
      if (worker.stdin.writableLength > 256 * 1024) { send({ type: 'error', error: 'local-service' }); ws.close(); return }
      worker.stdin.write(data)
    })
    ws.on('close', finish); ws.on('error', finish)
  })
}
