import json,sys,subprocess,time,itertools
from pathlib import Path
import argparse,base64,math
parser=argparse.ArgumentParser(description="Wait for a BS2 Lit preview with vertex-lit props, then optionally save the 3D view.")
parser.add_argument("pid",type=int)
parser.add_argument("map",help="Expected VMF filename including extension")
parser.add_argument("--exe",default=str(Path(__file__).with_name("hammerpro.exe")))
parser.add_argument("--output",type=Path)
parser.add_argument("--timeout",type=float,default=420)
args=parser.parse_args()
pid=args.pid

p=subprocess.Popen([args.exe,"--mcp"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,encoding="utf-8",creationflags=subprocess.CREATE_NO_WINDOW)
ids=itertools.count(1)
def rpc(method,params,notify=False):
 req=dict(jsonrpc="2.0",method=method,params=params)
 if not notify:req["id"]=next(ids)
 p.stdin.write(json.dumps(req)+"\n");p.stdin.flush()
 if notify:return
 while True:
  msg=json.loads(p.stdout.readline())
  if msg.get("id")==req["id"]:break
 if "error" in msg:raise RuntimeError(msg["error"])
 return msg["result"]
def call(name,**args):
 res=rpc("tools/call",dict(name=name,arguments=args))
 if res.get("isError"):raise RuntimeError(str(res)[:400])
 return res.get("structuredContent") or json.loads(res["content"][0]["text"])

def ready(s):
 v=s["preview"]
 r=s["realtime"]
 m=v["models"]
 return (s["render_mode"]=="lit" and s["tone"]["hdr"] and r["surface_in_view"]
         and r["lit_surface_refine"] and v["faces"]>0 and v["faces"]==v["baked_faces"]
         and not s["baking"] and not s["stale"] and m["pending"] is False
         and m["vertex_lit_props"]>0)

def sample():
 pin=call("use_instance",pid=pid)
 if not pin["connected"] or pin["pid"]!=pid or pin["map"].casefold()!=args.map.casefold():
  raise RuntimeError(f"Unexpected editor or map: {pin}")
 s=call("get_lighting_status")
 if not ready(s):return None
 return (call("get_map_info")["camera_3d"],s["preview"]["faces"],s["preview"]["models"],float(s["tone"]["scale"]))

def same(a,b):
 return a and b and a[:3]==b[:3] and math.isclose(a[3],b[3],abs_tol=.002)

try:
 rpc("initialize",dict(protocolVersion="2025-03-26",capabilities={},clientInfo=dict(name="lit-ready",version="1")))
 rpc("notifications/initialized",{},True)
 deadline=time.monotonic()+args.timeout
 previous=None
 while time.monotonic()<deadline:
  now=sample()
  if same(previous,now):
   if args.output:
    answer=rpc("tools/call",dict(name="screenshot_view",arguments=dict(view="3d",width=1600,height=900)))
    data=base64.b64decode(next(x["data"] for x in answer["content"] if x["type"]=="image"))
    if not same(now,sample()):
     previous=None
     continue
    with args.output.open("xb") as f:f.write(data)
   print(json.dumps(now))
   break
  previous=now
  time.sleep(2)
 else:raise SystemExit("Timed out waiting for refined HDR lighting, props and exposure")
finally:
 p.stdin.close()
 p.wait(timeout=10)
