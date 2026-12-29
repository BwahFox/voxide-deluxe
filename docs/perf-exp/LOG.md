# exp/perf log
Mean busy cycles per rendered frame (K); 60 fps needs 565 or less.
| step | FOREST1 | FOREST2 | CAVE1 | CAVE2 | CAVE3 | OPEN | DEMO8 | keep |
|---|---|---|---|---|---|---|---|---|
| 1.4.0 | 926 | 929 | 925 | 1119 | 875 | 497 | 872 | |
| cave cull | 926 | 935 | 932 | 1123 | 804 | 459 | 854 | yes |
| + view rectangles | 735 | 758 | 777 | 848 | 657 | 454 | 716 | yes |
| + GPU crops near faces | 705 | 725 | 729 | 798 | 624 | 412 | 681 | yes |
| wall faces sorted by height, halving search | 716 | 734 | 740 | 812 | 629 | 413 | 686 | no: planes hold ~8 faces |
| + near faces as one quad | 681 | 699 | 697 | 762 | 596 | 379 | 653 | yes |
| + plane spans, shared near-grid corners | 653 | 672 | 663 | 733 | 567 | 349 | 619 | yes |
| cave cull on 8x8x8 cells (tried/cave-cull-8x8x8.patch) | 672 | 687 | 664 | 730 | 585 | 361 | 622 | no: V2 caves are too connected |
| tile coverage test for hidden faces (simulated, tools/overdraw.py) | | | | | | | | no: 40-80% of polygons are hidden, but tiles catch 0-31 a frame |
| cave cull off again (now a lever) | 642 | 660 | 657 | 724 | 580 | 373 | 616 | yes |
| + plants: shape pass stops early, view box first | 631 | 650 | 651 | 707 | 561 | 373 | 614 | yes |
| edit store: reach table, one 27-cell scan, byte shapes | 631 | 650 | 650 | 707 | 561 | 372 | 534 | yes: DEMO1 worst frame 3.9M to 2.3M, same results |
| live play: streaming kept inside the current vblank (VOXIDE_STREAM_60) | 626 | 614 | 645 | 703 | 544 | 366 | - | yes: 60 fps frames FOREST2 26 to 38%, CAVE3 57 to 67% (measured with live streaming) |
| lever: VOXIDE_SEAL=0 (no hairline sealing) | 598 | 618 | 624 | 673 | 540 | 366 | 516 | off costs hairline gaps between blocks |
| lever: VOXIDE_MID=0 (no split of long near plates) | 613 | 632 | 632 | 671 | 537 | 361 | 521 | off bends textures near the camera |
| lever: VOXIDE_AO_QUADS=0 (no smooth corner shading) | 614 | 633 | 633 | 689 | 546 | 363 | 521 | off flattens near corners |
| (all three against) | 630 | 649 | 649 | 705 | 560 | 372 | 533 | |
| block outline works each corner out once | 624 | 643 | 645 | 700 | 554 | 372 | 531 | yes |
| profile taken again on this code | 621 | 639 | 642 | 696 | 549 | 366 | 522 | yes |
| lever: VOXIDE_WARP=2 through the software near path | 759 | 789 | 736 | 813 | 630 | 417 | 604 | off: +100-150K a frame |
| near grid points prepared once, clipper out of line | 617 | 635 | 636 | 685 | 545 | 360 | 518 | yes, pictures identical |
| lever: VOXIDE_WARP=3 through the software near path | 906 | 977 | 896 | 1036 | 743 | 518 | 730 | off: +150-350K a frame |

Shaped blocks (fences, doors, beds), take SLEEP (a fenced bedroom at night), mean busy:
1338K before; 826K once shapes stop being worked out after the 128-quad pool is full
and back faces are rejected before setup; 835K with hidden rail ends dropped, which
costs no less there because the freed quads go to a fence further off.

DEMO7 whole take (24,085 frames, fire in the trees), near-path build: mean 795K,
p50 661K, p99 2074K, 12% of frames over two vblanks. Not directly comparable with the
1.4.0 run of the same take (1209K, 919K, 5257K, 32.9%): that bench still ran the audit
hash every 60 ticks, which made some of its slowest frames.
