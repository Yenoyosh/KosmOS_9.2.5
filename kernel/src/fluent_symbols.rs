//! Shared 24px desktop symbol grid. Integer vector strokes; no allocations.
use super::*;
pub(super) fn draw(r:Rect,kind:Icon){
    if r.w<24||r.h<24{return;}
    let p=palette();let x=r.x+(r.w-24)/2;let y=r.y+(r.h-24)/2;
    let c=match kind{Icon::Folder=>[238,183,58],Icon::Browser=>[61,174,233],_=>p.text};
    let line=|a:usize,b:usize,d:usize,e:usize|console::gfx_draw_ui_line_rgb((x+a)as isize,(y+b)as isize,(x+d)as isize,(y+e)as isize,c[0],c[1],c[2]);
    let rect=|a,b,w,h|console::gfx_frame_rect_rgb(x+a,y+b,w,h,1,c[0],c[1],c[2]);
    match kind{
        Icon::Folder=>{rounded(Rect::new(x+2,y+5,9,5),1,[249,207,100],None);rounded(Rect::new(x+2,y+8,20,13),1,c,None);fill(Rect::new(x+3,y+9,18,1),[255,222,139]);},
        Icon::Terminal=>{rounded(Rect::new(x+1,y+3,22,18),2,[35,38,41],Some([99,104,109]));let white=[239,240,241];console::gfx_draw_ui_line_rgb((x+5)as isize,(y+8)as isize,(x+9)as isize,(y+12)as isize,white[0],white[1],white[2]);console::gfx_draw_ui_line_rgb((x+9)as isize,(y+12)as isize,(x+5)as isize,(y+16)as isize,white[0],white[1],white[2]);fill(Rect::new(x+12,y+16,6,1),white);},
        Icon::Back=>{line(3,12,21,12);line(3,12,10,5);line(3,12,10,19);},
        Icon::Home=>{line(2,11,12,2);line(12,2,22,11);line(5,10,5,21);line(5,21,19,21);line(19,21,19,10);rect(10,14,5,8);},
        Icon::Copy=>{rect(3,3,13,15);rounded(Rect::new(x+8,y+7,13,15),1,p.surface,Some(c));},
        Icon::Paste=>{rect(5,5,15,17);rounded(Rect::new(x+9,y+2,7,5),1,p.surface,Some(c));},
        Icon::Cut=>{line(5,3,18,17);line(19,3,6,17);rounded(Rect::new(x+2,y+16,7,7),3,p.surface,Some(c));rounded(Rect::new(x+15,y+16,7,7),3,p.surface,Some(c));},
        Icon::Trash=>{rect(6,7,13,15);line(4,5,21,5);line(9,2,16,2);line(10,10,10,18);line(15,10,15,18);},
        Icon::Close=>{line(5,5,19,19);line(19,5,5,19);},
        Icon::More=>{for i in 0..3{fill(Rect::new(x+5+i*6,y+11,2,2),c);}},
        Icon::Save=>{rect(3,2,18,20);rect(7,3,10,6);rect(7,14,10,8);},
        Icon::Settings=>{for i in 0..3{let yy=5+i*7;line(3,yy,21,yy);let xx=if i==1{8}else{16};rounded(Rect::new(x+xx-2,y+yy-2,5,5),1,p.surface,Some(c));}},
        Icon::Browser=>{rounded(Rect::new(x+2,y+2,20,20),10,p.surface,Some(c));line(3,12,21,12);line(12,3,12,21);line(6,6,18,6);line(6,18,18,18);},
        Icon::Info=>{rounded(Rect::new(x+2,y+2,20,20),10,p.surface,Some(c));fill(Rect::new(x+11,y+6,2,2),c);fill(Rect::new(x+11,y+10,2,8),c);},
        Icon::Power=>{rounded(Rect::new(x+3,y+4,18,18),9,p.surface,Some(c));fill(Rect::new(x+9,y+2,6,6),p.surface);fill(Rect::new(x+11,y+1,2,11),c);},
        Icon::Game=>{rounded(Rect::new(x+1,y+6,22,14),4,p.surface,Some(c));line(5,13,11,13);line(8,10,8,16);fill(Rect::new(x+16,y+11,2,2),c);fill(Rect::new(x+19,y+14,2,2),c);},
        Icon::Apps=>{for i in 0..4{rounded(Rect::new(x+3+(i%2)*10,y+3+(i/2)*10,8,8),2,[65,145,230],None);}},
        Icon::WallpaperStore=>{rect(2,3,20,16);line(3,17,10,9);line(10,9,16,15);line(16,15,21,10);rounded(Rect::new(x+16,y+2,8,8),3,p.accent,None);fill(Rect::new(x+19,y+3,2,6),[255,255,255]);fill(Rect::new(x+17,y+5,6,2),[255,255,255]);},
        Icon::ConnectFour=>{rounded(Rect::new(x+2,y+2,20,20),3,[34,63,105],None);for i in 0..9{rounded(Rect::new(x+4+(i%3)*6,y+4+(i/3)*6,4,4),2,if i%2==0{[60,160,255]}else{[77,215,100]},None);}},
        Icon::File|Icon::Editor=>{rect(5,2,14,20);for i in 0..3{line(8,8+i*4,16,8+i*4);}}
    }
}
