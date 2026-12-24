# Kills the real program at random moments of a renewal and checks the wifi would still work.
import subprocess,random,time,os,json,glob,re,sys
random.seed(int(sys.argv[2])); B=sys.argv[1]; H=os.environ['HOME']; root=H+'/.local/share/onramp/networks'; nm=os.environ['NM']; id=__import__('hashlib').sha256(b'https://x.arubanetworks.com/config\nCampus-Secure\nsam@example.edu').hexdigest()[:16]; prof=nm+'/00000000-0000-4000-8000-000000000000.profile'
subprocess.run(['python3','/w/seed.py','1'])
def broken():
    t=open(prof).read()
    m=re.search(r'802-1x.client-cert\n(.*)\n[\s\S]*802-1x.private-key\n(.*)\n',t)
    if not m: return None            # still the seeded profile
    c,k=m[1],m[2]
    if not(os.path.exists(c) and os.path.exists(k)): return f'profile names missing files {c}'
    a=subprocess.run(['openssl','x509','-in',c,'-noout','-pubkey'],capture_output=True).stdout; b=subprocess.run(['openssl','pkey','-in',k,'-pubout'],capture_output=True).stdout
    if a!=b or not a: return 'key and certificate do not belong together'
def record():
    try: return json.load(open(f'{root}/{id}/network.json'))
    except Exception as e: return None
t=time.time(); subprocess.run([B,'renew',id],check=True,capture_output=True); full=time.time()-t
bad=[];killed=0;end=time.time()+45;runs=0
while time.time()<end:
    p=subprocess.Popen([B,'renew',id],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); time.sleep(random.uniform(0,full*1.1)); killed+=p.poll() is None; p.kill(); p.wait(); runs+=1
    time.sleep(.03)                  # an nmcli that was already started finishes on its own
    if (e:=broken()): bad.append(e)
    if record() is None: bad.append('record unreadable')
r=subprocess.run([B,'renew',id],capture_output=True,text=True)
subprocess.run([B,'renew',id],check=True,capture_output=True)   # leftovers of killed runs go with the renewal after
print(f'full renewal {full*1000:.0f} ms | {runs} runs, {killed} killed midway | broken: {len(bad)} {bad[:2]} | next renewal: {r.stdout.strip() or r.stderr.strip()} | files left {len(glob.glob(root+"/"+id+"/*"))+len(glob.glob(root+"/"+id+"/.*"))} | profiles {len(glob.glob(nm+"/*.profile"))}')
if len(glob.glob(root+'/'+id+'/*'))!=8: print('FAIL leftovers stay behind')
