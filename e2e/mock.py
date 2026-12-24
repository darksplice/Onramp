# Pretend Aruba server. /tmp/mode: "" | "slow" (0.4 s per answer) | "503x<N>" (fail N times) | "down"
import http.server,ssl,json,subprocess,base64,os,time,tempfile
D='/tmp/ca'; os.makedirs(D,exist_ok=True); sh=lambda c,**k: subprocess.run(c,shell=True,check=True,capture_output=True,**k)
if not os.path.exists(D+'/ca.pem'):
    sh(f'openssl req -x509 -newkey rsa:2048 -nodes -keyout {D}/ca.key -out {D}/ca.pem -days 3000 -subj "/CN=Test CA" -addext basicConstraints=critical,CA:TRUE')
    sh(f'openssl req -newkey rsa:2048 -nodes -keyout {D}/s.key -out {D}/s.csr -subj "/CN=x.arubanetworks.com"')
    open(D+'/ext','w').write('subjectAltName=DNS:x.arubanetworks.com\nextendedKeyUsage=serverAuth\n')
    sh(f'openssl x509 -req -in {D}/s.csr -CA {D}/ca.pem -CAkey {D}/ca.key -days 300 -out {D}/s.pem -extfile {D}/ext')
    sh(f'cp {D}/ca.pem /usr/local/share/ca-certificates/test.crt && update-ca-certificates')
B='https://x.arubanetworks.com'; log=open('/tmp/server.log','a',buffering=1); fails=[0]
class H(http.server.BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(s,*a): pass
    def go(s):
        n=int(s.headers.get('Content-Length') or 0); body=s.rfile.read(n); log.write(f'{s.command} {s.path} conn={s.client_address[1]} ua={s.headers.get("User-Agent")}\n')
        mode=open('/tmp/mode').read().strip() if os.path.exists('/tmp/mode') else ''
        if mode=='slow': time.sleep(.4)
        if mode.startswith('503x') and fails[0]<int(mode[4:]): fails[0]+=1; return s.out(503,b'busy')
        k=s.headers.get('X-Cloudguest-Api-Key')
        if s.path=='/config': return s.out(200,json.dumps(dict(token_endpoint=B+'/token',userinfo_endpoint=B+'/user',passpoint_endpoint=B+'/pass',events_endpoint=B+'/events',reauth_url=B+'/portal')).encode())
        if s.path=='/token' and k=='once': return s.out(200,b'{"access_token":"long"}')
        if s.path=='/user' and k=='long': return s.out(200,b'{"organization_name":"Example High School","username":"sam@example.edu"}')
        if s.path=='/pass' and k in('long','t'): return s.out(200,json.dumps(dict(ssid='Campus-Secure',auth_method='eap_tls',recommended_identity='anonymous@x.cloudauth.net',server_trust_ca=open(D+'/ca.pem').read(),est_endpoint=B+'/est',est_token='est',refresh_at='2027-06-19T03:03:32+00:00')).encode())
        if s.path=='/est/simpleenroll' and s.headers.get('Authorization')=='Bearer est':
            with tempfile.TemporaryDirectory() as t:
                open(t+'/r','wb').write(base64.b64decode(body))
                sh(f'openssl x509 -req -inform DER -in {t}/r -CA {D}/ca.pem -CAkey {D}/ca.key -days 365 -out {t}/c && openssl crl2pkcs7 -nocrl -certfile {t}/c -outform DER -out {t}/p')
                return s.out(200,base64.encodebytes(open(t+'/p','rb').read()))
        if s.path.startswith('/rel/') and os.path.exists('/tmp'+s.path): return s.out(200,open('/tmp'+s.path,'rb').read())
        s.out(401,b'')
    def out(s,c,b): s.send_response(c); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    do_GET=do_POST=go
srv=http.server.ThreadingHTTPServer(('',443),H); c=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain(D+'/s.pem',D+'/s.key'); srv.socket=c.wrap_socket(srv.socket,server_side=True)
open('/tmp/ready','w'); srv.serve_forever()
