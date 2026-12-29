// randomUUID is secure-context-only; ordinary LAN HTTP still needs usable IDs.
export function createId(): string {
  if (typeof globalThis.crypto?.randomUUID === 'function') return globalThis.crypto.randomUUID()
  const bytes = new Uint8Array(16)
  if (globalThis.crypto?.getRandomValues) globalThis.crypto.getRandomValues(bytes)
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256)
  return Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
}

export async function copyText(text: string): Promise<boolean> {
  if (navigator.clipboard?.writeText) {
    try { await navigator.clipboard.writeText(text); return true } catch { /* use the HTTP-compatible fallback */ }
  }
  const input = document.createElement('textarea')
  const previous = document.activeElement as HTMLElement | null
  input.value = text
  input.setAttribute('readonly', '')
  input.style.cssText = 'position:fixed;left:-9999px;top:0;font-size:16px'
  document.body.append(input)
  input.select()
  let copied = false
  try { copied = document.execCommand('copy') } catch { /* address remains selectable in the sheet */ }
  input.remove()
  previous?.focus()
  return copied
}
