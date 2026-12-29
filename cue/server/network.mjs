import { networkInterfaces, hostname } from 'node:os'
import { randomBytes } from 'node:crypto'

export function getNetworkInfo(port, protocol = 'http') {
  const addresses = Object.entries(networkInterfaces()).filter(([name]) => !/loopback|vEthernet|docker|virtualbox|vmware|\bWSL\b/i.test(name)).flatMap(([, addresses]) => addresses || []).filter(address =>
    address && address.family === 'IPv4' && !address.internal &&
    /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(address.address),
  ).map(address => address.address)
  return { name: 'Cue', server: 'cue-local-v3', port, urls: [...new Set(addresses)].map(address => `${protocol}://${address}:${port}`), hostname: hostname() }
}

export function createNetworkHandler({ securePort, publicCertificate, fingerprint, httpPort = 5173, localSpeech = false } = {}) {
  const transfers = new Map()
  const ttl = 20 * 60 * 1000
  const json = (response, status, value) => {
    response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff' })
    response.end(JSON.stringify(value))
  }
  return async (request, response, next = () => json(response, 404, { error: 'Not found' })) => {
    const pathname = (request.url || '/').split('?')[0]
    if (!pathname.startsWith('/api/')) return next()
    const host = request.headers.host || ''
    if (request.headers.origin && request.headers.origin !== `http://${host}` && request.headers.origin !== `https://${host}`) return json(response, 403, { error: 'Open Cue directly to send a script.' })
    const port = Number(host.split(':').at(-1)) || 5173
    if (pathname === '/api/network' && request.method === 'GET') {
      const info = getNetworkInfo(port, request.socket.encrypted ? 'https' : 'http')
      return json(response, 200, { ...info, localSpeech: { available: localSpeech, language: 'en-US' }, secureUrls: securePort ? getNetworkInfo(securePort, 'https').urls : [], certificateUrl: `${getNetworkInfo(httpPort).urls[0] || `http://127.0.0.1:${httpPort}`}/api/voice-certificate`, fingerprint })
    }
    if (pathname === '/api/voice-certificate' && request.method === 'GET' && publicCertificate) {
      response.writeHead(200, { 'Content-Type': 'application/x-x509-ca-cert', 'Content-Disposition': 'attachment; filename="cue-local-voice.cer"', 'Cache-Control': 'no-store' })
      response.end(publicCertificate)
      return
    }
    const now = Date.now()
    for (const [key, value] of transfers) if (value.expiresAt <= now) transfers.delete(key)
    if (pathname === '/api/handoff' && request.method === 'POST') {
      if (transfers.size >= 20) return json(response, 429, { error: 'There are several active links. Try again after one expires.' })
      try {
        const chunks = []
        let bytes = 0
        for await (const chunk of request) {
          bytes += chunk.length
          if (bytes > 250_000) { json(response, 413, { error: 'This script is too large to send. Export it as text instead.' }); return }
          chunks.push(chunk)
        }
        const data = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        if (typeof data.title !== 'string' || !data.title.trim() || data.title.length > 100 || typeof data.text !== 'string' || !data.text.trim() || data.text.length > 200_000) return json(response, 400, { error: 'A title and a script are required.' })
        const token = randomBytes(24).toString('base64url')
        const expiresAt = now + ttl
        transfers.set(token, { title: data.title, text: data.text, expiresAt })
        return json(response, 201, { path: `/receive/${token}`, expiresAt })
      } catch { return json(response, 400, { error: 'The script could not be read. Try again.' }) }
    }
    if (pathname.startsWith('/api/handoff/') && request.method === 'GET') {
      const token = pathname.slice('/api/handoff/'.length)
      const script = /^[A-Za-z0-9_-]{32}$/.test(token) ? transfers.get(token) : null
      return script ? json(response, 200, script) : json(response, 404, { error: 'This link has expired. Make a new one on the sending device.' })
    }
    return json(response, 404, { error: 'Not found' })
  }
}
