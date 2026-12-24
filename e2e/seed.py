import json,os,time,sys,hashlib
root=os.path.expanduser('~/.local/share/onramp/networks'); now=int(time.time()); nm=os.environ.get('NM','/tmp/nm'); os.makedirs(nm,exist_ok=True)
for i,(s,o,u,d) in enumerate([("Campus-Secure","Example High School","sam@example.edu",364),("Office-WiFi","Example Company","sam@example.com",9),("Library","City Library","sam@example.org",120)][:int(sys.argv[1]) if len(sys.argv)>1 else 3]):
    id=hashlib.sha256(f'https://x.arubanetworks.com/config\n{s}\n{u}'.encode()).hexdigest()[:16]; p=f'00000000-0000-4000-8000-{i:012d}'; os.makedirs(f'{root}/{id}',exist_ok=True)
    for k in('key','cert','ca'): open(f'{root}/{id}/{k}-100.pem','w').write('x')
    json.dump(dict(id=id,ssid=s,organization=o,username=u,config_endpoint='https://x.arubanetworks.com/config',portal='https://x.arubanetworks.com/portal/abc',access_token='t',identity='anonymous@x.cloudauth.net',server_name='x.cloudauth.net',expires=now+d*86400+3600,renewed=now+(d-365)*86400,refresh_at=now+180*86400,generation=100,previous=0,profile=p,cert_ref='',warned=0),open(f'{root}/{id}/network.json','w'))
    open(f'{nm}/{p}.profile','w').write('x')
    if i==0: open(f'{nm}/{p}.active','w')
open(os.path.expanduser('~/.local/share/onramp/checked'),'w')
