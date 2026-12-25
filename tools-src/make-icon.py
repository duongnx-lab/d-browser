# Vẽ biểu tượng D-Browser: chữ D khoét từ một chiếc khiên tròn, mở ở bên phải.
import cairocffi as c, math, io, sys
from PIL import Image
def draw(n):
    s=c.ImageSurface(c.FORMAT_ARGB32,n,n); x=c.Context(s); x.scale(n/64,n/64)
    r=14; x.new_sub_path()
    for cx,cy,a in((64-r-2,2+r,-90),(64-r-2,64-r-2,0),(2+r,64-r-2,90),(2+r,2+r,180)): x.arc(cx,cy,r,math.radians(a),math.radians(a+90))
    x.close_path(); g=c.LinearGradient(0,0,0,64); g.add_color_stop_rgb(0,.06,.52,.44); g.add_color_stop_rgb(1,.02,.34,.31); x.set_source(g); x.fill()
    x.set_source_rgb(1,1,1); x.set_line_width(7.5); x.set_line_join(c.LINE_JOIN_ROUND)
    x.move_to(20,16); x.line_to(31,16); x.arc(31,32,16,-math.pi/2,math.pi/2); x.line_to(20,48); x.close_path(); x.stroke()
    x.set_source_rgb(1,.78,.3); x.arc(31,32,5,0,7); x.fill()
    b=io.BytesIO(); s.write_to_png(b); return Image.open(b).convert('RGBA')
sz=[16,20,24,32,48,64,128,256]; im=[draw(n) for n in sz]
im[-1].save(sys.argv[1],sizes=[(n,n) for n in sz],append_images=im[:-1])
