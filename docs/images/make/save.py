import sys
from PIL import Image
H, O = sys.argv[1:]
for s, d in (('w-ready', '1-ready'), ('w-link', '2-link'), ('w-allow', '4-allow'), ('w-control', '5-controlled'), ('w-terminal', '13-terminal-window')):
    Image.open(f'{H}/{s}.png').convert('RGB').save(f'{O}/{d}.png', optimize=True)
Image.open(f'{H}/w-banner.png').convert('RGB').crop((0, 0, 480, 152)).save(f'{O}/11-warning.png', optimize=True)
for s, d in (('phone-check', '3-number'), ('phone', '6-phone'), ('phone-sheet', '7-phone-controls'), ('phone-chat', '8-phone-chat'), ('phone-home', '9-computers'), ('phone-login', '10-password'), ('phone-terminal', '12-terminal'), ('phone-remember', '14-remember'), ('phone-dark', '15-wake'), ('phone-keys', '16-keys')):
    Image.open(f'{H}/{s}.png').convert('RGB').resize((412, 780), Image.LANCZOS).quantize(128).save(f'{O}/{d}.png', optimize=True)
