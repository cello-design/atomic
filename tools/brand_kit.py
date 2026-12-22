"""Build a portable identity archive from fresh Atomic exports. Run from the repo root."""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
from tempfile import TemporaryDirectory
import hashlib, json, os, shutil, subprocess, sys

def run(*args):
    subprocess.run([str(app), *map(str,args)], check=True)

app=Path(sys.argv[1] if len(sys.argv)>1 else 'target/debug/atomic.exe').resolve()
out=Path('out')
out.mkdir(exist_ok=True)
target=out/'Atomic-identity.zip'
with TemporaryDirectory(dir=out) as folder:
    stage=Path(os.path.relpath(folder))
    kit=stage/'Atomic identity'
    project=kit/'Project'
    project.parent.mkdir(exist_ok=False)
    run('--atomic-logo', project)
    for item in (project/'.atomic-generated').iterdir():
        if item.name.startswith('tabor-design-system'):
            item.unlink()
    for lock in project.rglob("*.lock"):
        lock.unlink()
    for part in ["SVG", "Icons", "PNG", "Kit","Print"]:
        (kit/part).mkdir()
    for asset in Path('assets/brand').glob('Atomic*'):
        shutil.copy2(asset,kit/('SVG' if asset.suffix=='.svg' else 'Icons')/asset.name)
    for name in ("Atomic","Compact"):
        shutil.copy2(project/f'{name}.tsx',kit/'Kit'/f'{name}.tsx')
        shutil.copy2(project/f'{name}.pdf',kit/'Print'/f'{name}.pdf')
    shutil.copy2(project/'tokens.json',kit/'Kit/tokens.json')
    shutil.copy2(project/'style.json',kit/'Kit/style.json')
    (kit/'Design system.html').write_text((project/'.atomic-generated/design-system.html').read_text().replace('./tabor-study.json', './Project/.atomic-generated/tabor-study.json'))
    shutil.copy2(project/'.atomic-generated/stylescape.svg',kit/'stylescape.svg')
    for name, sizes in [('Atomic',[512,1024,2048]),('Compact',[16,24,32,48,64,128,256,512,1024]),('Reverse',[512,1024]),('App icon',[1024])]:
        for px in sizes:
            path=kit/'PNG'/f'{name}-{px}.png'
            if px==1024: shutil.copyfile(project/f'{name}.png',path)
            else:
                run(project/'atomic.json','--select',name,'--scale',px/512,'--export',path,*(() if name=='Reverse' else ('--transparent',)))
            data=path.read_bytes()
            assert data[:8]==b'\x89PNG\r\n\x1a\n' and int.from_bytes(data[16:20],'big')==int.from_bytes(data[20:24],'big')==px
    shutil.copyfile('tools/identity-guide.md',kit/'README.md')
    files=sorted(p for p in kit.rglob('*') if p.is_file())
    for path in files:
        assert path.suffix not in ('.lock','.exe') and '.atomic-session' not in path.parts
        if path.suffix in ('.json','.svg','.html','.tsx','.md'):
            data=path.read_text().lower()
            assert not any(key in data for key in ('/mnt/c/','/home/','c:\\users','/users/','tail96d','wsl.exe')),path
    (kit/'SHA256SUMS').write_text(''.join(f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(kit).as_posix()}\n' for p in files))
    archive=stage/'verified.zip'
    with ZipFile(archive,'w',compression=ZIP_DEFLATED,compresslevel=9) as z:
        for p in files+[kit/'SHA256SUMS']:
            z.write(p,p.relative_to(stage))
    with ZipFile(archive) as z:
        assert z.testzip() is None
        z.extractall(stage/'verify')
    restored=stage/'verify'/'Atomic identity'/'Project'
    check=stage/'proof.png'
    run(restored/'atomic.json','--select','Atomic','--scale',2,'--transparent','--export',check)
    assert check.read_bytes()==(project/'Atomic.png').read_bytes()
    for r in json.load(open(restored/'.atomic-exports.json'))['entries']:
        assert (restored/r['path']).is_file() and (restored/'.atomic-history'/r['revision']).is_file()
    assert 'useKitColors = false' in (kit/'Kit/Atomic.tsx').read_text()
    (out/'Atomic').mkdir(exist_ok=True)
    for filename in ('Atomic.tsx','Compact.tsx','tokens.json','style.json','Atomic.png','Compact.png','Reverse.png','App icon.png','Atomic.pdf','Compact.pdf'):
        shutil.copyfile(project/filename,out/'Atomic'/filename)
    os.replace(archive,target)
    print(f'{target} verified with {len(files)+1} files, {target.stat().st_size} bytes')
