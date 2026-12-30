// Generate a Blood test suite from Producer's existing JS model; run from this directory.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
globalThis.crypto ??= crypto.webcrypto;
const modelPath = path.resolve(process.argv[2] || '../../studio-ui/movie-model.js');
const model = require(modelPath);
const literal = n => Number.isInteger(n) ? n.toFixed(1) : String(n);
const rates = ['24','25','30000/1001','60','60000/1001','120'];
const lines = ['namespace producerprobe','', '// Generated from movie-model.js with generate-parity.cjs; do not edit.'];
let count = 0;
for (const rate of rates) for (const reverse of [false,true]) for (const speed of [0,0.5,1,2]) for (const cut of [11,37,70]) {
 const fps = model.rate(rate), c = {id:'fixture',kind:'video',at:10,n:61,src:2,speed,reverse};
 const [left,right] = model.splitAt(c,cut,fps,null);
 lines.push('',`test "parity ${count} ${rate} reverse=${reverse} speed=${speed} cut=${cut}" {`,
 `    let c = Clip { at: ${c.at}, n: ${c.n}, src: ${literal(c.src)}, speed: ${literal(speed)}, reverse: ${reverse} }`,
 `    let fps = ${literal(fps)}`,`    let .Some(parts) = split(c, ${cut}, fps) else { assert false; return }`,
 `    assert parts.left.at == ${left.at} && parts.left.n == ${left.n}`, `    assert parts.right.at == ${right.at} && parts.right.n == ${right.n}`,
 `    assert near(parts.left.src, ${literal(left.src)})`, `    assert near(parts.right.src, ${literal(right.src)})`,
 `    assert near(source_at(parts.left, ${left.at}, fps), ${literal(model.sourceAt(left,left.at,fps))})`,
 `    assert near(source_at(parts.right, ${right.at+right.n-1}, fps), ${literal(model.sourceAt(right,right.at+right.n-1,fps))})`,
 `    assert parts.left.n + parts.right.n == c.n`, '}');
 count++;
}
fs.writeFileSync(path.join(__dirname,'parity_tests.blood'),lines.join('\n')+'\n');
console.log(JSON.stringify({cases:count,modelSha256:crypto.createHash('sha256').update(fs.readFileSync(modelPath)).digest('hex')}));
