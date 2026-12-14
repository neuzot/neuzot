"""Build a local, self-contained scene comparison from two test exports.

Set NEUZOT_SCENE_DIR to an existing absolute before or after directory
when running tools/verify.sh neuzot-drawer. Pass their parent to this tool.
"""
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
scenes = {}
for stage in ("before", "after"):
    files = sorted((root / stage).glob("*.json"))
    if len(files) != 108:
        raise SystemExit(f"{stage} needs all 108 layout samples")
    scenes[stage] = {f.stem: json.loads(f.read_text()) for f in files}
if scenes["before"].keys() != scenes["after"].keys():
    raise SystemExit("Mismatched scene names")
for name, scene in scenes["after"].items():
    if name.split("-")[-1] not in ("empty", "short", "long", "settings", "history"):
        continue
    def bounds(item):
        return next(box[1:] for box in item["actions"] if box[0] == "TranslateRun")
    reference = scenes["after"][name.rsplit("-", 1)[0] + "-empty"]
    if bounds(scene) != bounds(reference):
        raise SystemExit(f"Moving run button in {name}")
page = r"""<!doctype html><html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Neuzot · 드로어 배치 비교</title>
<style>
*{box-sizing:border-box}body{margin:0;background:#eff0ea;color:#202d2b;font:15px/1.6 system-ui,sans-serif}
main{max-width:1100px;margin:auto;padding:28px 20px}h1{font-size:28px;letter-spacing:-1px;margin:4px 0}
small{font-weight:750;letter-spacing:2px;color:#41685c}p{margin:4px 0 14px;color:#4a5e58}
nav,header,.pair{display:flex;gap:12px;flex-wrap:wrap;align-items:center}
nav{margin:16px 0}label{display:flex;gap:7px;align-items:center}select{font:inherit;background:white;border:1px solid #c4cfc6;border-radius:8px;padding:6px}
.pair{align-items:start;justify-content:center;gap:24px}article{min-width:0;max-width:100%}
h2{font-size:15px;font-weight:650;margin:6px 0}canvas{display:block;max-width:100%;height:auto;border-radius:12px;box-shadow:0 5px 14px #10251a1a}
output{display:block;padding:10px 14px;background:#deeadf;border-radius:8px;margin-bottom:12px}
</style><main><small>NEUZOT　/　DRAWER</small><h1>드로어 배치 비교</h1>
<p>수정 전후 소스에서 계산한 배치도입니다. 실제 화면과 글꼴, 줄바꿈, 투명도, 아이콘은 다를 수 있습니다. 예시 문장만 사용했습니다.</p>
<nav><label>장면<select id="scene"><option value="short">짧은 원문</option><option value="empty">빈 화면</option><option value="long">긴 원문</option><option value="settings">번역 설정</option><option value="history">최근 번역</option><option value="ai">AI</option><option value="apps">앱</option><option value="term">터미널</option><option value="system">시스템</option></select></label>
<label>폭<select id="size"><option>360</option><option>320</option><option>480</option></select></label>
<label>글자 설정<select id="font"><option>13</option><option>17</option></select></label>
<label><input type="checkbox" id="light">밝은 테마</label><label><input type="checkbox" id="boxes">클릭 영역</label></nav>
<output id="metric"></output><div class="pair"><article><h2>수정 전</h2><canvas id="before"></canvas></article><article><h2>수정 후</h2><canvas id="after"></canvas></article></div></main>
<script>
const data=SCENES, el=id=>document.getElementById(id);
function draw(id,d){
 const c=el(id),g=c.getContext('2d');c.width=d.width*2;c.height=d.height*2;c.style.width=d.width+'px';g.scale(2,2);
 g.fillStyle='#252829';g.fillRect(0,0,d.width,d.height);
 const srgb=x=>Math.round(255*(x<=.0031308?12.92*x:1.055*x**(1/2.4)-.055));
 for(const [[x,y,w,h],r,[a,b,c,o]] of d.rects){
  g.fillStyle='rgba('+[srgb(a),srgb(b),srgb(c),o]+')';g.beginPath();g.roundRect(x,y,w,h,Math.max(0,r));g.fill();
 }
 for(const [str,x,y,w,h,fs,bold,center,r,gc,b,clip] of d.labels){
  g.save();g.beginPath();g.rect(x,clip?clip[0]:y,w,clip?clip[1]-clip[0]:h);g.clip();
  g.font=(bold?'600 ':'400 ')+fs+'px "IBM Plex Sans KR", sans-serif';g.fillStyle='rgb('+[r,gc,b]+')';
  g.textBaseline='middle';g.textAlign=center?'center':'left';let line='',top=y+fs*.62;
  const emit=()=>{g.fillText(line,center?x+w/2:x,top);top+=fs*1.25;line=''};
  for(const ch of str){if(ch==='\n'){emit();continue}if(g.measureText(line+ch).width>w&&line)emit();line+=ch}emit();g.restore();
 }
 for(const [k,x,y,w,h] of d.actions){
  const icon={ToggleMenu:'☰',ToggleDrawerSide:'◧',TranslateCopy:'⧉',AiSendOrStop:'↑'}[k];
  if(icon){g.font='16px sans-serif';g.fillStyle=el('light').checked?'#354340':'#c6cbbc';g.textAlign='center';g.textBaseline='middle';g.fillText(icon,x+w/2,y+h/2)}
  if(el('boxes').checked){g.strokeStyle='#ed865c';g.strokeRect(x+.5,y+.5,w-1,h-1)}
 }
}
function update(){
 const key=[el('size').value,el('font').value,el('light').checked,el('scene').value].join('-');
 const a=data.before[key],b=data.after[key];draw('before',a);draw('after',b);
 const pos=(d,k)=>d.actions.find(v=>v[0]===k)?.[2];
 const labels=[['TranslateCycleTarget','대상 언어'],['TranslateRun','번역 버튼'],['AiSendOrStop','전송 버튼']];
 el('metric').textContent=labels.filter(([k])=>pos(a,k)!=null&&pos(b,k)!=null).map(([k,t])=>t+' 상단 위치 '+Math.round(pos(a,k))+' → '+Math.round(pos(b,k))+' px').join('　·　')||('드로어 크기 '+a.width+' × '+a.height+' px');
}
document.querySelector('nav').onchange=update;update();
</script></html>"""
output = root / "index.html"
output.write_text(page.replace("SCENES", json.dumps(scenes,ensure_ascii=False).replace("</","<\\/")))
print(output)
