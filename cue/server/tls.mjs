import forge from 'node-forge'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { X509Certificate, randomBytes } from 'node:crypto'

export function ensureLocalTLS(directory, addresses, hostname) {
  mkdirSync(directory, { recursive: true, mode: 0o700 })
  const file = name => resolve(directory, name)
  let ca, caKey
  if (existsSync(file('root.pem')) && existsSync(file('root-key.pem'))) {
    ca = forge.pki.certificateFromPem(readFileSync(file('root.pem'), 'utf8'))
    caKey = forge.pki.privateKeyFromPem(readFileSync(file('root-key.pem'), 'utf8'))
  } else {
    const keys = forge.pki.rsa.generateKeyPair(2048)
    ca = forge.pki.createCertificate(); caKey = keys.privateKey
    ca.publicKey = keys.publicKey; ca.serialNumber = `01${randomBytes(16).toString('hex')}`
    ca.validity.notBefore = new Date(Date.now() - 86_400_000)
    ca.validity.notAfter = new Date(Date.now() + 5 * 365 * 86_400_000)
    const attrs = [{ name: 'commonName', value: 'Cue Local Voice' }]
    ca.setSubject(attrs); ca.setIssuer(attrs)
    ca.setExtensions([{ name: 'basicConstraints', cA: true, critical: true }, { name: 'keyUsage', keyCertSign: true, cRLSign: true, critical: true }])
    ca.sign(caKey, forge.md.sha256.create())
    writeFileSync(file('root.pem'), forge.pki.certificateToPem(ca), { mode: 0o600 })
    writeFileSync(file('root-key.pem'), forge.pki.privateKeyToPem(caKey), { mode: 0o600 })
  }
  const rootPem = forge.pki.certificateToPem(ca)
  const required = ['127.0.0.1', ...addresses]
  let valid = false
  if (existsSync(file('server.pem')) && existsSync(file('server-key.pem'))) {
    const cert = new X509Certificate(readFileSync(file('server.pem')))
    valid = required.every(address => Boolean(cert.checkIP(address))) && Date.parse(cert.validTo) > Date.now() + 7 * 86_400_000
  }
  if (!valid) {
    const keys = forge.pki.rsa.generateKeyPair(2048)
    const cert = forge.pki.createCertificate()
    cert.publicKey = keys.publicKey; cert.serialNumber = `01${randomBytes(16).toString('hex')}`
    cert.validity.notBefore = new Date(Date.now() - 86_400_000)
    cert.validity.notAfter = new Date(Date.now() + 365 * 86_400_000)
    cert.setSubject([{ name: 'commonName', value: hostname }]); cert.setIssuer(ca.subject.attributes)
    cert.setExtensions([
      { name: 'basicConstraints', cA: false, critical: true },
      { name: 'keyUsage', digitalSignature: true, keyEncipherment: true, critical: true },
      { name: 'extKeyUsage', serverAuth: true },
      { name: 'subjectAltName', altNames: [{ type: 2, value: 'localhost' }, { type: 2, value: hostname }, ...required.map(ip => ({ type: 7, ip }))] },
    ])
    cert.sign(caKey, forge.md.sha256.create())
    writeFileSync(file('server.pem'), forge.pki.certificateToPem(cert), { mode: 0o600 })
    writeFileSync(file('server-key.pem'), forge.pki.privateKeyToPem(keys.privateKey), { mode: 0o600 })
  }
  return {
    key: readFileSync(file('server-key.pem')),
    cert: readFileSync(file('server.pem'), 'utf8') + rootPem,
    publicCertificate: new X509Certificate(rootPem).raw,
    fingerprint: new X509Certificate(rootPem).fingerprint256,
  }
}
