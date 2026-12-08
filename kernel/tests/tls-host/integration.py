"""Exercise the actual KosmOS verifier against a local OpenSSL TLS 1.3 server.
Requires Python cryptography, OpenSSL and the built `handshake` test binary.
All generated private keys stay in a temporary directory, outside the image.
"""
from pathlib import Path
from tempfile import TemporaryDirectory
from datetime import datetime,timedelta,timezone
import socket,subprocess,time
from cryptography import x509
from cryptography.x509.oid import NameOID
from cryptography.hazmat.primitives import hashes,serialization
from cryptography.hazmat.primitives.asymmetric import rsa,ec

HERE=Path(__file__).resolve().parent
CLIENT=HERE/'target/x86_64-unknown-linux-gnu/debug/handshake'
now=datetime.now(timezone.utc)
def name(n):return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME,n)])
def cert(subject,issuer,key,signer,ca=False,expired=False):
    b=x509.CertificateBuilder().subject_name(subject).issuer_name(issuer).public_key(key.public_key()).serial_number(x509.random_serial_number())
    b=b.not_valid_before(now-timedelta(days=4)).not_valid_after(now+timedelta(days=-2 if expired else 30))
    b=b.add_extension(x509.BasicConstraints(ca=ca,path_length=None),critical=True)
    if not ca:
        # The first SAN exceeds the old 64-byte parser limit. It must not
        # prevent matching the second, ordinary hostname.
        b=b.add_extension(x509.SubjectAlternativeName([x509.DNSName('a'*60+'.'+'b'*30+'.test'),x509.DNSName('kosmos.test')]),critical=False)
    return b.sign(signer,hashes.SHA384() if isinstance(signer,ec.EllipticCurvePrivateKey) else hashes.SHA256())

with TemporaryDirectory(prefix='kosmos-tls-') as d:
    d=Path(d)
    rk=rsa.generate_private_key(public_exponent=65537,key_size=2048)
    ik=ec.generate_private_key(ec.SECP384R1());lk=ec.generate_private_key(ec.SECP256R1())
    root=cert(name('KosmOS integration root'),name('KosmOS integration root'),rk,rk,True)
    intermediate=cert(name('KosmOS intermediate'),root.subject,ik,rk,True)
    (d/'root.der').write_bytes(root.public_bytes(serialization.Encoding.DER))
    (d/'key.pem').write_bytes(lk.private_bytes(serialization.Encoding.PEM,serialization.PrivateFormat.PKCS8,serialization.NoEncryption()))
    # Include the root in the server's chain, exercising chain-prefix handling.
    (d/'chain.pem').write_bytes(intermediate.public_bytes(serialization.Encoding.PEM)+root.public_bytes(serialization.Encoding.PEM))
    def run(label,hostname='kosmos.test',expired=False,trust=None):
        leaf=cert(name('kosmos.test'),intermediate.subject,lk,ik,expired=expired)
        (d/'leaf.pem').write_bytes(leaf.public_bytes(serialization.Encoding.PEM))
        with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
        p=subprocess.Popen(['openssl','s_server','-accept',f'127.0.0.1:{port}','-cert',str(d/'leaf.pem'),'-key',str(d/'key.pem'),'-cert_chain',str(d/'chain.pem'),'-tls1_3','-ciphersuites','TLS_AES_128_GCM_SHA256','-www','-quiet'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                try:
                    with socket.create_connection(('127.0.0.1',port),.1):break
                except OSError:time.sleep(.02)
            result=subprocess.run([str(CLIENT),'127.0.0.1',str(port),str(trust or d/'root.der'),hostname],text=True,capture_output=True,timeout=15)
            expected=label=='valid'
            assert (result.returncode==0)==expected,(label,result.stdout,result.stderr)
            print(label+': '+(result.stdout+result.stderr).strip())
            if label=='wrong hostname':assert 'HostnameMismatch' in result.stderr
            if label=='expired':assert 'CertificateExpired' in result.stderr
            if label=='untrusted root':assert 'UnknownIssuer' in result.stderr
        finally:p.terminate();p.wait(timeout=5)
    run('valid')
    run('wrong hostname','wrong.test')
    run('expired',expired=True)
    run('untrusted root',trust=HERE/'../../certs/ISRG_Root_X1.der')
