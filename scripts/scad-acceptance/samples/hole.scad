// SPDX-License-Identifier: CC0-1.0
// recipe-id: synthetic-hole
// Exact: V=(width*depth-pi*radius^2)*height; edited volume uses the same formula.
$fn=128;
width=20; depth=20; height=10; radius=2;
difference() { cube([width,depth,height]); translate([width/2,depth/2,-1]) cylinder(r=radius,h=height+2); }
