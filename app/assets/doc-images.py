import sys,os
from PIL import Image
s,o=sys.argv[1:]; os.makedirs(o,exist_ok=True)
op=lambda n: Image.open(f'{s}/{n}.png').convert('RGB')
def save(im,n): im.quantize(255,dither=0).save(f'{o}/{n}.png',optimize=True) if n not in('interface','onion','out-of-peg','animate','valeur-tapee','xsheet','accueil','document','light-table','couleurs','themes','styles','couleurs-courbes') else im.save(f'{o}/{n}.png',optimize=True); print(n,im.size,os.path.getsize(f'{o}/{n}.png')//1024,'KB')
for n,src,box in [('interface','doc-interface',None),('onion','doc-onion',(382,148,1166,592)),('reglages-onion','doc-onion-panel',(412,434,788,628)),('out-of-peg','doc-peg',(382,108,1166,592)),('selection','doc-select',(798,4,1342,470)),('plage','doc-right-numbers',(10,640,1000,934)),('boucle','doc-loop',(388,290,1300,930)),
 ('courbes','doc-graph',(752,588,1494,944)),('panneau-curve','doc-curve-graph',(1168,406,1494,942)),('compositeur','doc-compose',(350,58,1494,634)),('groupe-deplie','doc-group-compose',(350,58,1494,634)),('xsheet','doc-xsheet',(870,0,1500,560)),('menu-circulaire','doc-pie',(540,225,1010,520)),('commande','doc-command',(590,316,934,618)),('python','doc-trust',(590,316,934,671)),
 ('addons','manage',(374,137,1126,682)),('accueil','doc-splash',(252,147,1248,803)),('document','doc-setup',(454,226,1046,720)),('menu-calque','doc-right-layer',(10,532,760,948)),
 ('expositions','doc-right-cells',(380,405,1050,948)),('outils','doc-tools',(264,58,424,620)),('reglages-pinceau','doc-brush',(544,111,980,908)),('light-table','doc-light',(382,148,1166,592)),
 ('animate','doc-animate',(360,148,1166,616)),('valeur-tapee','doc-typed',(640,240,1064,524)),('courbes-echelle','doc-scales-graph',(752,588,1494,944)),('cle-clic-droit','doc-key-right-compose',(420,90,820,500)),('ajouter-node','doc-add-compose',(350,58,1200,480)),('export','doc-export',(229,191,1271,759)),('preferences','doc-prefs',(374,137,1126,812)),
 ('raccourcis','doc-keys',(374,137,1126,812)),('editer-menus','doc-pies',(254,223,1230,735)),('apparence-menus','doc-pie-look',(254,223,1230,735)),('menu-icones','doc-icons-pie',(600,225,950,520)),('menu-addons','doc-menu',(2,8,462,232)),('recuperation','doc-recover',(474,344,1026,606))]:
    im=op(src); save(im.crop(box) if box else im,n)
b=(10,324,341,687); im=Image.new('RGB',(331*2+20,363),(27,27,27))
for i,n in enumerate(['brushes-ink','brushes-stars']): im.paste(op(n).crop(b),(i*351,0))
save(im,'pinceaux')
a,b=op('doc-color-simple').crop((8,60,262,636)),op('doc-color-advanced').crop((8,60,262,636)); im=Image.new('RGB',(538,576),(27,27,27)); im.paste(a,(0,0)); im.paste(b,(284,0)); save(im,'couleurs')
save(op('style-right').crop((8,60,330,412)),'styles')
save(op('style-curves').crop((752,638,1494,944)),'couleurs-courbes')
save(op('doc-window-menu').crop((230,8,560,503)),'menu-window')
im=Image.new('RGB',(1560,460),(127,127,127))
for i,n in enumerate(['doc-interface','doc-theme-light','doc-theme-darker']): im.paste(op(n).crop((0,0,760,690)).resize((507,460),Image.LANCZOS),(i*526,0))
save(im,'themes')
im=Image.new('RGB',(980,300),(27,27,27)); im.paste(op('fx-none'),(0,0)); im.paste(op('fx-my-addon-stripes'),(500,0)); save(im,'effet')
