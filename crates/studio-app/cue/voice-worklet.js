class CuePCM extends AudioWorkletProcessor {
  constructor() {
    super()
    this.samples = []
    this.position = 0
    // 80 ms at 16 kHz: don't hold a fifth of a spoken second before sending it.
    this.output = new Int16Array(1280)
    this.used = 0
    this.energy = 0
  }
  process(inputs) {
    const input = inputs[0]?.[0]
    if (!input) return true
    for (const sample of input) this.samples.push(sample)
    const step = sampleRate / 16000
    while (this.position + 1 < this.samples.length) {
      const index = Math.floor(this.position), mix = this.position - index
      const value = Math.max(-1, Math.min(1, this.samples[index] * (1 - mix) + this.samples[index + 1] * mix))
      this.output[this.used++] = value * (value < 0 ? 32768 : 32767)
      this.energy += value * value
      this.position += step
      if (this.used === this.output.length) {
        const buffer = this.output.buffer
        this.port.postMessage({ pcm: buffer, level: Math.sqrt(this.energy / this.used) }, [buffer])
        this.output = new Int16Array(1280); this.used = 0; this.energy = 0
      }
    }
    const consumed = Math.min(Math.floor(this.position), this.samples.length - 1)
    this.samples.splice(0, consumed); this.position -= consumed
    return true
  }
}
registerProcessor('cue-pcm', CuePCM)
