# A screen that went dark: all black, until a key or the mouse does something.
import tkinter as tk
r = tk.Tk()
r.overrideredirect(True)
r.geometry('1280x720+0+0')
tk.Canvas(r, width=1280, height=720, bg='black', highlightthickness=0, cursor='none').pack()
for e in ('KeyPress', 'Motion', 'ButtonPress'):
    r.bind_all(f'<{e}>', lambda _: r.destroy())
r.after(200, r.focus_force)
r.mainloop()
