import ctypes,time,sys
X=ctypes.CDLL('libX11.so.6');T=ctypes.CDLL('libXtst.so.6');X.XOpenDisplay.restype=ctypes.c_void_p
d=ctypes.c_void_p(X.XOpenDisplay(b':97'))
for a in sys.argv[1:]:
    x,y,b=map(int,a.split(',')); T.XTestFakeMotionEvent(d,-1,x,y,0);X.XFlush(d);time.sleep(.2)
    if b: T.XTestFakeButtonEvent(d,b,1,0);T.XTestFakeButtonEvent(d,b,0,0);X.XFlush(d);time.sleep(1.2)
T.XTestFakeMotionEvent(d,-1,515,755,0);X.XFlush(d);time.sleep(.5)
