import tkinter as tk
r=tk.Tk(); r.overrideredirect(True); r.geometry('1280x720+0+0'); c=tk.Canvas(r,width=1280,height=720,bg='#2f5d8a',highlightthickness=0); c.pack()
c.create_rectangle(0,680,1280,720,fill='#1b2430',width=0); c.create_text(1235,700,text='10:24',fill='white',font=('Ubuntu',13))
c.create_rectangle(190,70,1090,620,fill='#f7f7f5',width=0); c.create_rectangle(190,70,1090,108,fill='#dcdcd8',width=0)
c.create_text(640,89,text='Shopping list',fill='#222',font=('Ubuntu',14,'bold'))
for i,t in enumerate(['Rice noodles','Beef','Star anise','Cinnamon','Ginger','Lime']): c.create_text(240,160+i*62,anchor='w',text='•  '+t,fill='#222',font=('Ubuntu',22))
d=c.create_rectangle(10,690,30,710,fill='#4a90d9',width=0); n=0
def tick():
    global n; n+=1; c.itemconfig(d,fill='#4a90d9' if n//30%2 else '#4a90da'); r.after(16,tick)
r.config(cursor='left_ptr'); tick(); r.mainloop()
