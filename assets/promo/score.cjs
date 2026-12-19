const rate=48000, N=22*rate, tau=2*Math.PI
const mix=new Float32Array(N*2)
let seed=27
function noise(){seed=(Math.imul(seed,1664525)+1013904223)>>>0;return seed/2147483648-1}
function add(at,dur,gain,pan,sound){
  const start=Math.round(at*rate), len=Math.min(N-start,Math.round(dur*rate))
  for(let i=0;i<len;i++){
    const s=gain*sound(i/rate)*Math.min(1,i/90,(len-i)/960)
    mix[2*(start+i)]+=s*(1-pan)
    mix[2*(start+i)+1]+=s*(1+pan)
  }
}
function key(at,midi,gain,decay,pan){
  const w=tau*440*2**((midi-69)/12)
  add(at,decay*6,gain,pan,t=>{
    const a=w*t, strike=Math.exp(-t/.13)
    return (1-Math.exp(-t/.006))*Math.exp(-t/decay)*
      (.72*Math.sin(a+.7*strike*Math.sin(2*a))+.28*Math.sin(a*1.002)+
      .19*Math.sin(2.001*a)+.11*strike*Math.sin(4.013*a))
  })
}
const chords=[
  [0,38,54,57,61,64],[2,33,52,56,59,61],
  [4,35,54,57,61,62],[6,31,50,54,57,59],
  [8,38,54,57,61,64],[10,33,52,56,59,61],
  [12,35,54,57,61,62],[13,31,50,54,57,59],
  [15,28,50,55,59,62],[16,33,52,57,59,62],
  [18,38,54,57,61,64]
]
for(const [at,bass,...notes] of chords){
  notes.forEach((m,i)=>key(at+i*.024,m,.104,at===18?1.25:.55,(i-1.5)*.22))
  key(at,bass,.22,.46,0)
  if(![12,15,18].includes(at)){
    key(at+1.27,bass+12,.115,.19,0)
    notes.slice(1).forEach((m,i)=>key(at+.78+i*.014,m,.042,.23,.22))
  }
}
for(const [at,m] of [[.28,69],[.52,73],[1.27,76],[2.26,71],[3,69],[3.77,64],
  [4.52,66],[5.28,69],[6.28,71],[7.02,69],[7.77,73],
  [8.28,69],[8.53,73],[9.11,76],[9.39,78],[10.53,76],[11.27,73],
  [12.27,71],[13.28,69],[14.11,71],[14.39,74],[15.53,71],[16.27,69],[17,64],
  [18.28,69],[18.53,73],[19.03,76],[19.54,74]]){
  key(at,m,.105,at>19?.69:.32,.12)
  key(at+.375,m,.024,.23,-.42)
}
for(let i=0;i<7;i++){
  const at=4+i*2
  for(const p of [0,.77,1.5])add(at+p,.36,.29,0,t=>Math.sin(tau*(57*t+2.4*(1-Math.exp(-37*t))))*Math.exp(-14*t))
  for(const p of [.5,1.5]){
    add(at+p,.12,.082,-.14,t=>Math.exp(-38*t)*(Math.sin(1100*t)+noise()*.85))
  }
  for(const p of [.27,.77,1.27,1.77]){
    let prev=0
    add(at+p,.105,.038,.29,t=>{const n=noise(),x=n-prev;prev=n;return x*Math.exp(-44*t)})
  }
}
for(const cut of [4,8,13,18]){
  let lp=0
  add(cut-.37,.47,.15,-.1,t=>(lp=.92*lp+.08*noise())*Math.sin(Math.PI*t/.47)**3)
}
for(const at of [9.1,14.1]){
  add(at,.14,.052,.15,t=>Math.sin(tau*(1330*t-2700*t*t))*Math.exp(-34*t))
}
for(let i=0;i<mix.length;i++){
  const tail=Math.min(1,(mix.length-i)/(rate*2.2))
  mix[i]=.86*Math.tanh(1.65*mix[i])*tail**2
}
process.stdout.write(Buffer.from(mix.buffer))
