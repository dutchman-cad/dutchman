// SPDX-License-Identifier: CC0-1.0
// recipe-id: synthetic-polygon
// Exact: V=width*depth*height/2; edited volume uses the same formula.
$fn=128;
width=6; depth=8; height=10;
linear_extrude(height=height) polygon([[0,0],[width,0],[0,depth]]);
