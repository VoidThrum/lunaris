import tkinter as tk, sys, time
log=open(sys.argv[1],'w',buffering=1)
r=tk.Tk(); r.overrideredirect(True); r.geometry('1280x720+0+0'); c=tk.Canvas(r,width=1280,height=720,bg='#204060',highlightthickness=0); c.pack()
box=c.create_rectangle(0,300,120,420,fill='orange'); n=0
def tick():
    global n; n+=1; x=(n*12)%1280; c.coords(box,x,300,x+120,420); r.after(8,tick)
for e in ('Motion','ButtonPress','ButtonRelease','KeyPress','KeyRelease'):
    r.bind_all(f'<{e}>',lambda ev,e=e: log.write(f'{time.time():.4f} {e} {ev.x_root} {ev.y_root} {getattr(ev,"num","")} {getattr(ev,"keysym","")}\n'))
# (Tk has a binding of its own for what is pressed with Alt.)
r.bind_all('<Alt-KeyPress>',lambda ev: log.write(f'{time.time():.4f} KeyPress {ev.x_root} {ev.y_root} ?? {ev.keysym}\n'))
def pasted(ev):
    log.write(f'{time.time():.4f} KeyPress {ev.x_root} {ev.y_root} ?? {ev.keysym}\n')
    try: text=r.clipboard_get()
    except tk.TclError as e: text=f'({e})'
    open(sys.argv[1].rsplit('/',1)[0]+'/clip','w').write(text)
r.bind_all('<Control-v>',pasted,add='+')
tick(); r.after(300,lambda:r.focus_force()); r.mainloop()
