#!/usr/bin/env python3
"""Freeze Windows Yoshu's hand-labelled multinomial NB into a compact no_std blob.
No synthetic training examples. Python is only the offline build/export/test tool.
"""
from pathlib import Path
from collections import defaultdict
import math,struct,sys,hashlib
R=Path(__file__).resolve().parents[1]
D=R/'tools/yoshu_training'
OUT=R/'kernel/src/yoshu_model.bin'
LABELS='OPEN_APP CLOSE_APP CREATE_FILE MOVE_FILE COPY_FILE DELETE_FILE LIST_FILES READ_FILE WRITE_FILE RENAME_FILE CREATE_DIR RESTART_SYSTEM SHUTDOWN_SYSTEM SYS_INFO HELP CANCEL UNKNOWN CHANGE_SETTINGS SMALL_TALK DELETE_DIR RENAME_DIR COPY_DIR MOVE_DIR'.split()
Q=512

def normal(s):
    tr={'ä':'ae','ö':'oe','ü':'ue','ß':'ss','Ä':'ae','Ö':'oe','Ü':'ue'}
    s=''.join(tr.get(c,c.lower()) if c.isalnum() else ' ' for c in s)
    return ' '.join(s.split())

def features(s):
    seen={}
    for tok in normal(s).split():
        if len(tok.encode('utf-8'))>40: continue
        if len(tok.encode('utf-8'))>=2:seen['w:'+tok]=None
        chars='^'+tok+'$'
        for size in (3,4):
            for i in range(len(chars)-size+1):seen[f'c{size}:'+chars[i:i+size]]=None
    return tuple(seen.keys())

def fnv(s):
    x=0xcbf29ce484222325
    for b in s.encode('utf-8'):
        x=((x^b)*0x100000001b3)&0xffffffffffffffff
    return x

def train():
    docs=[0]*23; total=[0]*23;counts=defaultdict(lambda:[0]*23); samples=[]
    for li,raw in enumerate((D/'train.tsv').read_text('utf-8').splitlines(),1):
        if not raw or raw.startswith('#'):continue
        label,sep,text=raw.partition('\t')
        assert sep and label in LABELS and text.strip(),f'invalid training row {li}'
        ix=LABELS.index(label);docs[ix]+=1;samples.append((ix,text))
        for f in features(text):counts[f][ix]+=1;total[ix]+=1
    assert all(docs) and len(samples)>=300
    fhash={}
    for f in counts:
        h=fnv(f)
        assert h not in fhash or fhash[h]==f,f'hash collision: {f}'
        fhash[h]=f
    vocab=len(counts);alls=sum(docs)
    priors=[round(math.log((docs[i]+1)/(alls+23))*Q) for i in range(23)]
    weights={}
    for f,c in counts.items():
        weights[fnv(f)]=tuple(round(math.log((c[i]+1)/(total[i]+vocab))*Q) for i in range(23))
    # Magic, version, class_count, scale, feature_count, training_examples, 23 priors.
    blob=bytearray(struct.pack('<4sHHII',b'YBN1',23,Q,len(weights),len(samples)))
    blob+=struct.pack('<23i',*priors)
    for key,values in sorted(weights.items()):
        assert all(-32768<=v<=32767 for v in values)
        blob+=struct.pack('<Q23h',key,*values)
    OUT.write_bytes(blob)
    return weights,priors,samples

def predict(text,weights,priors):
    feats=features(text)
    scores=list(priors);matches=0
    for f in feats:
        if fhash:=weights.get(fnv(f)):
            matches+=1
            for i in range(23):scores[i]+=fhash[i]
    order=sorted(range(23),key=lambda i:scores[i],reverse=True)
    a,b=order[:2]
    return LABELS[a],round((scores[a]-scores[b])/Q,2),round(matches/max(1,len(feats)),2),matches

def main():
    weights,priors,samples=train()
    tests=[]
    for li,row in enumerate((D/'test.tsv').read_text('utf-8').splitlines(),1):
        if not row or row.startswith('#'):continue
        a,sep,s=row.partition('\t');assert sep and a in LABELS,(li,row);tests.append((a,s))
    a_train={normal(s) for _,s in samples};assert not any(normal(s) in a_train for _,s in tests),'train/test overlap'
    correct=0;verified=0;precise=0
    for gold,s in tests:
        guess,margin,cover,matches=predict(s,weights,priors)
        correct+=(guess==gold)
        if margin>=2.0 and cover>=0.25 and matches>=3:
            verified+=1;precise+=(guess==gold)
    print('Hand-labelled train:',len(samples),'held-out test:',len(tests),'features:',len(weights),'model bytes:',OUT.stat().st_size)
    print(f'Top-1 test accuracy {correct}/{len(tests)} ({correct/len(tests)*100:.1f}%).')
    print(f'High-margin subset {precise}/{verified} ({(precise/verified*100 if verified else 0):.1f}%), coverage {verified}/{len(tests)}. Not safety calibrated.')
    for prompt in ['reboot den pc','fahr das ding runter','erstelle eine datei namens hallo.txt auf dem desktop','kopiere die datei nach /USER/DOCUMENTS','Wie geht es dir?','bitte nicht loeschen','ich will nur quatschen']:
        print(prompt,'=>',predict(prompt,weights,priors))
    (D/'FROZEN_MODEL_INFO.txt').write_text(f'Yoshu Windows Naive Bayes, 23 labels, quantized 1/{Q} log scores\nHand-labelled samples: {len(samples)}\nDistinct hashed features: {len(weights)}\nHeld-out exact-label top1: {correct}/{len(tests)}\nHigh-margin test subset: {precise}/{verified}\nModel bytes: {OUT.stat().st_size}\nBlob sha256: {hashlib.sha256(OUT.read_bytes()).hexdigest()}\n',encoding='utf-8')

if __name__=='__main__':main()
