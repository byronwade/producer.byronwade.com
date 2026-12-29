import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'

test('microphone capture delivers continuous 16 kHz audio in under 100 ms batches', () => {
  for (const rate of [44100, 48000]) {
    let Processor, elapsed = 0
    const packets = []
    const sandbox = {
      sampleRate: rate,
      AudioWorkletProcessor: class { port = { postMessage: packet => packets.push({ ...packet, at: elapsed }) } },
      registerProcessor: (_name, implementation) => { Processor = implementation },
    }
    vm.runInNewContext(readFileSync(new URL('../public/voice-worklet.js', import.meta.url), 'utf8'), sandbox)
    const processor = new Processor()
    for (let start = 0; start < rate; start += 128) {
      const samples = Float32Array.from({ length: 128 }, (_, index) => Math.sin(2 * Math.PI * 440 * (start + index) / rate) * .25)
      elapsed = (start + 128) / rate * 1000
      processor.process([[samples]])
    }
    assert.ok(packets.length >= 10, `${rate} Hz microphone must deliver at least ten updates per second`)
    let previous = 0, count = 0
    for (const packet of packets) {
      assert.ok(packet.at - previous <= 100, `capture held speech for ${packet.at - previous} ms`)
      assert.ok(packet.level > .16 && packet.level < .19)
      count += packet.pcm.byteLength / 2
      previous = packet.at
    }
    assert.ok(count > 14400 && count <= 16100, `expected one second of 16 kHz PCM, received ${count} samples`)
  }
})
