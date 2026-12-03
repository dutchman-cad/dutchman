// SPDX-License-Identifier: CC0-1.0
// recipe-id: synthetic-rotate
// Exact: V=pi*((radius+width)^2-radius^2)*height; edited volume uses the same formula.
$fn=128;
radius=4; width=2; height=3;
rotate_extrude() translate([radius,0]) square([width,height]);
