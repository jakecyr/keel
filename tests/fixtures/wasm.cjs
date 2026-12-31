// Run with Node against a module emitted by the Keel CLI. BigInt is an
// independent oracle for checked instructions including signed boundaries.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const moduleBytes = fs.readFileSync(process.argv[2]);
assert(WebAssembly.validate(moduleBytes));
const program = new WebAssembly.Module(moduleBytes);
assert.deepEqual(WebAssembly.Module.imports(program), []);
const f = new WebAssembly.Instance(program, {}).exports;
assert.equal(f["math.square"], undefined);
assert.equal(f.private_helper, undefined);
const min = -(1n << 63n);
const max = ~min;
const trap = (fn) => assert.throws(fn, WebAssembly.RuntimeError);
for (const x of [min, min+1n, -10000000000n, -2n, -1n, 0n, 1n, 2n, 30000000000n, max]) {
  for (const y of [min, -2n, -1n, 0n, 1n, 3n, max]) {
    for (const [name, op] of Object.entries({
      add: () => x+y, sub: () => x-y, mul: () => x*y,
      div: () => x/y, rem: () => x%y,
    })) {
      const actual = () => f[name](x,y);
      if (["div","rem"].includes(name) && (y === 0n || (x === min && y === -1n))) {
        trap(actual);
      } else {
        const expected = op();
        if (expected < min || expected > max) trap(actual);
        else assert.equal(actual(), expected);
      }
    }
  }
}
for (let n=0n; n<=1000n; n+=17n) {
  assert.equal(f.sum_squares(n), n*(n+1n)*(2n*n+1n)/6n);
}
assert.equal(f.divides(4n,0n),0);
assert.equal(f.divides(4n,2n),1);
assert.equal(f.sign(-3n),3n);
assert.equal(f.sign(3n),3n);
assert.equal(f.branch(1,0n),1);
assert.equal(f.branch(0,4n),1);
assert.equal(f.check(5n),undefined);
trap(()=>f.branch(2,1n));
trap(()=>f.branch(0,0n));
trap(()=>f.sign(min));
trap(()=>f.sum_squares(-1n));
trap(()=>f.sum_squares(1001n));
trap(()=>f.bad_post(1n));
trap(()=>f.check(0n));
