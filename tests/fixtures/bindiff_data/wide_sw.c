/* wide_sw.c (generated once, each body one of three shapes). wide_sw switches densely over 0..579,
   past 512 entries; cases 530 and 531 run the bodies of cases 7 and 8, and
   EDIT swaps them, so only two jump table entries past the 512th differ.
   narrow_sw is a small switch no build changes. */
extern int wide_ext(int);
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif
EXPORT int wide_sw(int op, int x)
{
    switch (op) {
    case 0:
        return wide_ext(x ^ 1) + 2;
    case 1:
        return x * 6 - 13;
    case 2:
        return (x << (11 % 13)) + 24;
    case 3:
        return wide_ext(x ^ 16) + 35;
    case 4:
        return x * 21 - 46;
    case 5:
        return (x << (26 % 13)) + 57;
    case 6:
        return wide_ext(x ^ 31) + 68;
    case 7:
#ifndef EDIT
    case 530:
#else
    case 531:
#endif
        return x * 36 - 79;
    case 8:
#ifndef EDIT
    case 531:
#else
    case 530:
#endif
        return (x << (41 % 13)) + 90;
    case 9:
        return wide_ext(x ^ 46) + 101;
    case 10:
        return x * 51 - 112;
    case 11:
        return (x << (56 % 13)) + 123;
    case 12:
        return wide_ext(x ^ 61) + 134;
    case 13:
        return x * 66 - 145;
    case 14:
        return (x << (71 % 13)) + 156;
    case 15:
        return wide_ext(x ^ 76) + 167;
    case 16:
        return x * 81 - 178;
    case 17:
        return (x << (86 % 13)) + 189;
    case 18:
        return wide_ext(x ^ 91) + 200;
    case 19:
        return x * 96 - 211;
    case 20:
        return (x << (101 % 13)) + 222;
    case 21:
        return wide_ext(x ^ 106) + 233;
    case 22:
        return x * 111 - 244;
    case 23:
        return (x << (116 % 13)) + 255;
    case 24:
        return wide_ext(x ^ 121) + 266;
    case 25:
        return x * 126 - 277;
    case 26:
        return (x << (131 % 13)) + 288;
    case 27:
        return wide_ext(x ^ 136) + 299;
    case 28:
        return x * 141 - 310;
    case 29:
        return (x << (146 % 13)) + 321;
    case 30:
        return wide_ext(x ^ 151) + 332;
    case 31:
        return x * 156 - 343;
    case 32:
        return (x << (161 % 13)) + 354;
    case 33:
        return wide_ext(x ^ 166) + 365;
    case 34:
        return x * 171 - 376;
    case 35:
        return (x << (176 % 13)) + 387;
    case 36:
        return wide_ext(x ^ 181) + 398;
    case 37:
        return x * 186 - 409;
    case 38:
        return (x << (191 % 13)) + 420;
    case 39:
        return wide_ext(x ^ 196) + 431;
    case 40:
        return x * 201 - 442;
    case 41:
        return (x << (206 % 13)) + 453;
    case 42:
        return wide_ext(x ^ 211) + 464;
    case 43:
        return x * 216 - 475;
    case 44:
        return (x << (221 % 13)) + 486;
    case 45:
        return wide_ext(x ^ 226) + 497;
    case 46:
        return x * 231 - 508;
    case 47:
        return (x << (236 % 13)) + 519;
    case 48:
        return wide_ext(x ^ 241) + 530;
    case 49:
        return x * 246 - 541;
    case 50:
        return (x << (251 % 13)) + 552;
    case 51:
        return wide_ext(x ^ 256) + 563;
    case 52:
        return x * 261 - 574;
    case 53:
        return (x << (266 % 13)) + 585;
    case 54:
        return wide_ext(x ^ 271) + 596;
    case 55:
        return x * 276 - 607;
    case 56:
        return (x << (281 % 13)) + 618;
    case 57:
        return wide_ext(x ^ 286) + 629;
    case 58:
        return x * 291 - 640;
    case 59:
        return (x << (296 % 13)) + 651;
    case 60:
        return wide_ext(x ^ 301) + 662;
    case 61:
        return x * 306 - 673;
    case 62:
        return (x << (311 % 13)) + 684;
    case 63:
        return wide_ext(x ^ 316) + 695;
    case 64:
        return x * 321 - 706;
    case 65:
        return (x << (326 % 13)) + 717;
    case 66:
        return wide_ext(x ^ 331) + 728;
    case 67:
        return x * 336 - 739;
    case 68:
        return (x << (341 % 13)) + 750;
    case 69:
        return wide_ext(x ^ 346) + 761;
    case 70:
        return x * 351 - 772;
    case 71:
        return (x << (356 % 13)) + 783;
    case 72:
        return wide_ext(x ^ 361) + 794;
    case 73:
        return x * 366 - 805;
    case 74:
        return (x << (371 % 13)) + 816;
    case 75:
        return wide_ext(x ^ 376) + 827;
    case 76:
        return x * 381 - 838;
    case 77:
        return (x << (386 % 13)) + 849;
    case 78:
        return wide_ext(x ^ 391) + 860;
    case 79:
        return x * 396 - 871;
    case 80:
        return (x << (401 % 13)) + 882;
    case 81:
        return wide_ext(x ^ 406) + 893;
    case 82:
        return x * 411 - 904;
    case 83:
        return (x << (416 % 13)) + 915;
    case 84:
        return wide_ext(x ^ 421) + 926;
    case 85:
        return x * 426 - 937;
    case 86:
        return (x << (431 % 13)) + 948;
    case 87:
        return wide_ext(x ^ 436) + 959;
    case 88:
        return x * 441 - 970;
    case 89:
        return (x << (446 % 13)) + 981;
    case 90:
        return wide_ext(x ^ 451) + 992;
    case 91:
        return x * 456 - 1003;
    case 92:
        return (x << (461 % 13)) + 1014;
    case 93:
        return wide_ext(x ^ 466) + 1025;
    case 94:
        return x * 471 - 1036;
    case 95:
        return (x << (476 % 13)) + 1047;
    case 96:
        return wide_ext(x ^ 481) + 1058;
    case 97:
        return x * 486 - 1069;
    case 98:
        return (x << (491 % 13)) + 1080;
    case 99:
        return wide_ext(x ^ 496) + 1091;
    case 100:
        return x * 501 - 1102;
    case 101:
        return (x << (506 % 13)) + 1113;
    case 102:
        return wide_ext(x ^ 511) + 1124;
    case 103:
        return x * 516 - 1135;
    case 104:
        return (x << (521 % 13)) + 1146;
    case 105:
        return wide_ext(x ^ 526) + 1157;
    case 106:
        return x * 531 - 1168;
    case 107:
        return (x << (536 % 13)) + 1179;
    case 108:
        return wide_ext(x ^ 541) + 1190;
    case 109:
        return x * 546 - 1201;
    case 110:
        return (x << (551 % 13)) + 1212;
    case 111:
        return wide_ext(x ^ 556) + 1223;
    case 112:
        return x * 561 - 1234;
    case 113:
        return (x << (566 % 13)) + 1245;
    case 114:
        return wide_ext(x ^ 571) + 1256;
    case 115:
        return x * 576 - 1267;
    case 116:
        return (x << (581 % 13)) + 1278;
    case 117:
        return wide_ext(x ^ 586) + 1289;
    case 118:
        return x * 591 - 1300;
    case 119:
        return (x << (596 % 13)) + 1311;
    case 120:
        return wide_ext(x ^ 601) + 1322;
    case 121:
        return x * 606 - 1333;
    case 122:
        return (x << (611 % 13)) + 1344;
    case 123:
        return wide_ext(x ^ 616) + 1355;
    case 124:
        return x * 621 - 1366;
    case 125:
        return (x << (626 % 13)) + 1377;
    case 126:
        return wide_ext(x ^ 631) + 1388;
    case 127:
        return x * 636 - 1399;
    case 128:
        return (x << (641 % 13)) + 1410;
    case 129:
        return wide_ext(x ^ 646) + 1421;
    case 130:
        return x * 651 - 1432;
    case 131:
        return (x << (656 % 13)) + 1443;
    case 132:
        return wide_ext(x ^ 661) + 1454;
    case 133:
        return x * 666 - 1465;
    case 134:
        return (x << (671 % 13)) + 1476;
    case 135:
        return wide_ext(x ^ 676) + 1487;
    case 136:
        return x * 681 - 1498;
    case 137:
        return (x << (686 % 13)) + 1509;
    case 138:
        return wide_ext(x ^ 691) + 1520;
    case 139:
        return x * 696 - 1531;
    case 140:
        return (x << (701 % 13)) + 1542;
    case 141:
        return wide_ext(x ^ 706) + 1553;
    case 142:
        return x * 711 - 1564;
    case 143:
        return (x << (716 % 13)) + 1575;
    case 144:
        return wide_ext(x ^ 721) + 1586;
    case 145:
        return x * 726 - 1597;
    case 146:
        return (x << (731 % 13)) + 1608;
    case 147:
        return wide_ext(x ^ 736) + 1619;
    case 148:
        return x * 741 - 1630;
    case 149:
        return (x << (746 % 13)) + 1641;
    case 150:
        return wide_ext(x ^ 751) + 1652;
    case 151:
        return x * 756 - 1663;
    case 152:
        return (x << (761 % 13)) + 1674;
    case 153:
        return wide_ext(x ^ 766) + 1685;
    case 154:
        return x * 771 - 1696;
    case 155:
        return (x << (776 % 13)) + 1707;
    case 156:
        return wide_ext(x ^ 781) + 1718;
    case 157:
        return x * 786 - 1729;
    case 158:
        return (x << (791 % 13)) + 1740;
    case 159:
        return wide_ext(x ^ 796) + 1751;
    case 160:
        return x * 801 - 1762;
    case 161:
        return (x << (806 % 13)) + 1773;
    case 162:
        return wide_ext(x ^ 811) + 1784;
    case 163:
        return x * 816 - 1795;
    case 164:
        return (x << (821 % 13)) + 1806;
    case 165:
        return wide_ext(x ^ 826) + 1817;
    case 166:
        return x * 831 - 1828;
    case 167:
        return (x << (836 % 13)) + 1839;
    case 168:
        return wide_ext(x ^ 841) + 1850;
    case 169:
        return x * 846 - 1861;
    case 170:
        return (x << (851 % 13)) + 1872;
    case 171:
        return wide_ext(x ^ 856) + 1883;
    case 172:
        return x * 861 - 1894;
    case 173:
        return (x << (866 % 13)) + 1905;
    case 174:
        return wide_ext(x ^ 871) + 1916;
    case 175:
        return x * 876 - 1927;
    case 176:
        return (x << (881 % 13)) + 1938;
    case 177:
        return wide_ext(x ^ 886) + 1949;
    case 178:
        return x * 891 - 1960;
    case 179:
        return (x << (896 % 13)) + 1971;
    case 180:
        return wide_ext(x ^ 901) + 1982;
    case 181:
        return x * 906 - 1993;
    case 182:
        return (x << (911 % 13)) + 2004;
    case 183:
        return wide_ext(x ^ 916) + 2015;
    case 184:
        return x * 921 - 2026;
    case 185:
        return (x << (926 % 13)) + 2037;
    case 186:
        return wide_ext(x ^ 931) + 2048;
    case 187:
        return x * 936 - 2059;
    case 188:
        return (x << (941 % 13)) + 2070;
    case 189:
        return wide_ext(x ^ 946) + 2081;
    case 190:
        return x * 951 - 2092;
    case 191:
        return (x << (956 % 13)) + 2103;
    case 192:
        return wide_ext(x ^ 961) + 2114;
    case 193:
        return x * 966 - 2125;
    case 194:
        return (x << (971 % 13)) + 2136;
    case 195:
        return wide_ext(x ^ 976) + 2147;
    case 196:
        return x * 981 - 2158;
    case 197:
        return (x << (986 % 13)) + 2169;
    case 198:
        return wide_ext(x ^ 991) + 2180;
    case 199:
        return x * 996 - 2191;
    case 200:
        return (x << (1001 % 13)) + 2202;
    case 201:
        return wide_ext(x ^ 1006) + 2213;
    case 202:
        return x * 1011 - 2224;
    case 203:
        return (x << (1016 % 13)) + 2235;
    case 204:
        return wide_ext(x ^ 1021) + 2246;
    case 205:
        return x * 1026 - 2257;
    case 206:
        return (x << (1031 % 13)) + 2268;
    case 207:
        return wide_ext(x ^ 1036) + 2279;
    case 208:
        return x * 1041 - 2290;
    case 209:
        return (x << (1046 % 13)) + 2301;
    case 210:
        return wide_ext(x ^ 1051) + 2312;
    case 211:
        return x * 1056 - 2323;
    case 212:
        return (x << (1061 % 13)) + 2334;
    case 213:
        return wide_ext(x ^ 1066) + 2345;
    case 214:
        return x * 1071 - 2356;
    case 215:
        return (x << (1076 % 13)) + 2367;
    case 216:
        return wide_ext(x ^ 1081) + 2378;
    case 217:
        return x * 1086 - 2389;
    case 218:
        return (x << (1091 % 13)) + 2400;
    case 219:
        return wide_ext(x ^ 1096) + 2411;
    case 220:
        return x * 1101 - 2422;
    case 221:
        return (x << (1106 % 13)) + 2433;
    case 222:
        return wide_ext(x ^ 1111) + 2444;
    case 223:
        return x * 1116 - 2455;
    case 224:
        return (x << (1121 % 13)) + 2466;
    case 225:
        return wide_ext(x ^ 1126) + 2477;
    case 226:
        return x * 1131 - 2488;
    case 227:
        return (x << (1136 % 13)) + 2499;
    case 228:
        return wide_ext(x ^ 1141) + 2510;
    case 229:
        return x * 1146 - 2521;
    case 230:
        return (x << (1151 % 13)) + 2532;
    case 231:
        return wide_ext(x ^ 1156) + 2543;
    case 232:
        return x * 1161 - 2554;
    case 233:
        return (x << (1166 % 13)) + 2565;
    case 234:
        return wide_ext(x ^ 1171) + 2576;
    case 235:
        return x * 1176 - 2587;
    case 236:
        return (x << (1181 % 13)) + 2598;
    case 237:
        return wide_ext(x ^ 1186) + 2609;
    case 238:
        return x * 1191 - 2620;
    case 239:
        return (x << (1196 % 13)) + 2631;
    case 240:
        return wide_ext(x ^ 1201) + 2642;
    case 241:
        return x * 1206 - 2653;
    case 242:
        return (x << (1211 % 13)) + 2664;
    case 243:
        return wide_ext(x ^ 1216) + 2675;
    case 244:
        return x * 1221 - 2686;
    case 245:
        return (x << (1226 % 13)) + 2697;
    case 246:
        return wide_ext(x ^ 1231) + 2708;
    case 247:
        return x * 1236 - 2719;
    case 248:
        return (x << (1241 % 13)) + 2730;
    case 249:
        return wide_ext(x ^ 1246) + 2741;
    case 250:
        return x * 1251 - 2752;
    case 251:
        return (x << (1256 % 13)) + 2763;
    case 252:
        return wide_ext(x ^ 1261) + 2774;
    case 253:
        return x * 1266 - 2785;
    case 254:
        return (x << (1271 % 13)) + 2796;
    case 255:
        return wide_ext(x ^ 1276) + 2807;
    case 256:
        return x * 1281 - 2818;
    case 257:
        return (x << (1286 % 13)) + 2829;
    case 258:
        return wide_ext(x ^ 1291) + 2840;
    case 259:
        return x * 1296 - 2851;
    case 260:
        return (x << (1301 % 13)) + 2862;
    case 261:
        return wide_ext(x ^ 1306) + 2873;
    case 262:
        return x * 1311 - 2884;
    case 263:
        return (x << (1316 % 13)) + 2895;
    case 264:
        return wide_ext(x ^ 1321) + 2906;
    case 265:
        return x * 1326 - 2917;
    case 266:
        return (x << (1331 % 13)) + 2928;
    case 267:
        return wide_ext(x ^ 1336) + 2939;
    case 268:
        return x * 1341 - 2950;
    case 269:
        return (x << (1346 % 13)) + 2961;
    case 270:
        return wide_ext(x ^ 1351) + 2972;
    case 271:
        return x * 1356 - 2983;
    case 272:
        return (x << (1361 % 13)) + 2994;
    case 273:
        return wide_ext(x ^ 1366) + 3005;
    case 274:
        return x * 1371 - 3016;
    case 275:
        return (x << (1376 % 13)) + 3027;
    case 276:
        return wide_ext(x ^ 1381) + 3038;
    case 277:
        return x * 1386 - 3049;
    case 278:
        return (x << (1391 % 13)) + 3060;
    case 279:
        return wide_ext(x ^ 1396) + 3071;
    case 280:
        return x * 1401 - 3082;
    case 281:
        return (x << (1406 % 13)) + 3093;
    case 282:
        return wide_ext(x ^ 1411) + 3104;
    case 283:
        return x * 1416 - 3115;
    case 284:
        return (x << (1421 % 13)) + 3126;
    case 285:
        return wide_ext(x ^ 1426) + 3137;
    case 286:
        return x * 1431 - 3148;
    case 287:
        return (x << (1436 % 13)) + 3159;
    case 288:
        return wide_ext(x ^ 1441) + 3170;
    case 289:
        return x * 1446 - 3181;
    case 290:
        return (x << (1451 % 13)) + 3192;
    case 291:
        return wide_ext(x ^ 1456) + 3203;
    case 292:
        return x * 1461 - 3214;
    case 293:
        return (x << (1466 % 13)) + 3225;
    case 294:
        return wide_ext(x ^ 1471) + 3236;
    case 295:
        return x * 1476 - 3247;
    case 296:
        return (x << (1481 % 13)) + 3258;
    case 297:
        return wide_ext(x ^ 1486) + 3269;
    case 298:
        return x * 1491 - 3280;
    case 299:
        return (x << (1496 % 13)) + 3291;
    case 300:
        return wide_ext(x ^ 1501) + 3302;
    case 301:
        return x * 1506 - 3313;
    case 302:
        return (x << (1511 % 13)) + 3324;
    case 303:
        return wide_ext(x ^ 1516) + 3335;
    case 304:
        return x * 1521 - 3346;
    case 305:
        return (x << (1526 % 13)) + 3357;
    case 306:
        return wide_ext(x ^ 1531) + 3368;
    case 307:
        return x * 1536 - 3379;
    case 308:
        return (x << (1541 % 13)) + 3390;
    case 309:
        return wide_ext(x ^ 1546) + 3401;
    case 310:
        return x * 1551 - 3412;
    case 311:
        return (x << (1556 % 13)) + 3423;
    case 312:
        return wide_ext(x ^ 1561) + 3434;
    case 313:
        return x * 1566 - 3445;
    case 314:
        return (x << (1571 % 13)) + 3456;
    case 315:
        return wide_ext(x ^ 1576) + 3467;
    case 316:
        return x * 1581 - 3478;
    case 317:
        return (x << (1586 % 13)) + 3489;
    case 318:
        return wide_ext(x ^ 1591) + 3500;
    case 319:
        return x * 1596 - 3511;
    case 320:
        return (x << (1601 % 13)) + 3522;
    case 321:
        return wide_ext(x ^ 1606) + 3533;
    case 322:
        return x * 1611 - 3544;
    case 323:
        return (x << (1616 % 13)) + 3555;
    case 324:
        return wide_ext(x ^ 1621) + 3566;
    case 325:
        return x * 1626 - 3577;
    case 326:
        return (x << (1631 % 13)) + 3588;
    case 327:
        return wide_ext(x ^ 1636) + 3599;
    case 328:
        return x * 1641 - 3610;
    case 329:
        return (x << (1646 % 13)) + 3621;
    case 330:
        return wide_ext(x ^ 1651) + 3632;
    case 331:
        return x * 1656 - 3643;
    case 332:
        return (x << (1661 % 13)) + 3654;
    case 333:
        return wide_ext(x ^ 1666) + 3665;
    case 334:
        return x * 1671 - 3676;
    case 335:
        return (x << (1676 % 13)) + 3687;
    case 336:
        return wide_ext(x ^ 1681) + 3698;
    case 337:
        return x * 1686 - 3709;
    case 338:
        return (x << (1691 % 13)) + 3720;
    case 339:
        return wide_ext(x ^ 1696) + 3731;
    case 340:
        return x * 1701 - 3742;
    case 341:
        return (x << (1706 % 13)) + 3753;
    case 342:
        return wide_ext(x ^ 1711) + 3764;
    case 343:
        return x * 1716 - 3775;
    case 344:
        return (x << (1721 % 13)) + 3786;
    case 345:
        return wide_ext(x ^ 1726) + 3797;
    case 346:
        return x * 1731 - 3808;
    case 347:
        return (x << (1736 % 13)) + 3819;
    case 348:
        return wide_ext(x ^ 1741) + 3830;
    case 349:
        return x * 1746 - 3841;
    case 350:
        return (x << (1751 % 13)) + 3852;
    case 351:
        return wide_ext(x ^ 1756) + 3863;
    case 352:
        return x * 1761 - 3874;
    case 353:
        return (x << (1766 % 13)) + 3885;
    case 354:
        return wide_ext(x ^ 1771) + 3896;
    case 355:
        return x * 1776 - 3907;
    case 356:
        return (x << (1781 % 13)) + 3918;
    case 357:
        return wide_ext(x ^ 1786) + 3929;
    case 358:
        return x * 1791 - 3940;
    case 359:
        return (x << (1796 % 13)) + 3951;
    case 360:
        return wide_ext(x ^ 1801) + 3962;
    case 361:
        return x * 1806 - 3973;
    case 362:
        return (x << (1811 % 13)) + 3984;
    case 363:
        return wide_ext(x ^ 1816) + 3995;
    case 364:
        return x * 1821 - 4006;
    case 365:
        return (x << (1826 % 13)) + 4017;
    case 366:
        return wide_ext(x ^ 1831) + 4028;
    case 367:
        return x * 1836 - 4039;
    case 368:
        return (x << (1841 % 13)) + 4050;
    case 369:
        return wide_ext(x ^ 1846) + 4061;
    case 370:
        return x * 1851 - 4072;
    case 371:
        return (x << (1856 % 13)) + 4083;
    case 372:
        return wide_ext(x ^ 1861) + 4094;
    case 373:
        return x * 1866 - 4105;
    case 374:
        return (x << (1871 % 13)) + 4116;
    case 375:
        return wide_ext(x ^ 1876) + 4127;
    case 376:
        return x * 1881 - 4138;
    case 377:
        return (x << (1886 % 13)) + 4149;
    case 378:
        return wide_ext(x ^ 1891) + 4160;
    case 379:
        return x * 1896 - 4171;
    case 380:
        return (x << (1901 % 13)) + 4182;
    case 381:
        return wide_ext(x ^ 1906) + 4193;
    case 382:
        return x * 1911 - 4204;
    case 383:
        return (x << (1916 % 13)) + 4215;
    case 384:
        return wide_ext(x ^ 1921) + 4226;
    case 385:
        return x * 1926 - 4237;
    case 386:
        return (x << (1931 % 13)) + 4248;
    case 387:
        return wide_ext(x ^ 1936) + 4259;
    case 388:
        return x * 1941 - 4270;
    case 389:
        return (x << (1946 % 13)) + 4281;
    case 390:
        return wide_ext(x ^ 1951) + 4292;
    case 391:
        return x * 1956 - 4303;
    case 392:
        return (x << (1961 % 13)) + 4314;
    case 393:
        return wide_ext(x ^ 1966) + 4325;
    case 394:
        return x * 1971 - 4336;
    case 395:
        return (x << (1976 % 13)) + 4347;
    case 396:
        return wide_ext(x ^ 1981) + 4358;
    case 397:
        return x * 1986 - 4369;
    case 398:
        return (x << (1991 % 13)) + 4380;
    case 399:
        return wide_ext(x ^ 1996) + 4391;
    case 400:
        return x * 2001 - 4402;
    case 401:
        return (x << (2006 % 13)) + 4413;
    case 402:
        return wide_ext(x ^ 2011) + 4424;
    case 403:
        return x * 2016 - 4435;
    case 404:
        return (x << (2021 % 13)) + 4446;
    case 405:
        return wide_ext(x ^ 2026) + 4457;
    case 406:
        return x * 2031 - 4468;
    case 407:
        return (x << (2036 % 13)) + 4479;
    case 408:
        return wide_ext(x ^ 2041) + 4490;
    case 409:
        return x * 2046 - 4501;
    case 410:
        return (x << (2051 % 13)) + 4512;
    case 411:
        return wide_ext(x ^ 2056) + 4523;
    case 412:
        return x * 2061 - 4534;
    case 413:
        return (x << (2066 % 13)) + 4545;
    case 414:
        return wide_ext(x ^ 2071) + 4556;
    case 415:
        return x * 2076 - 4567;
    case 416:
        return (x << (2081 % 13)) + 4578;
    case 417:
        return wide_ext(x ^ 2086) + 4589;
    case 418:
        return x * 2091 - 4600;
    case 419:
        return (x << (2096 % 13)) + 4611;
    case 420:
        return wide_ext(x ^ 2101) + 4622;
    case 421:
        return x * 2106 - 4633;
    case 422:
        return (x << (2111 % 13)) + 4644;
    case 423:
        return wide_ext(x ^ 2116) + 4655;
    case 424:
        return x * 2121 - 4666;
    case 425:
        return (x << (2126 % 13)) + 4677;
    case 426:
        return wide_ext(x ^ 2131) + 4688;
    case 427:
        return x * 2136 - 4699;
    case 428:
        return (x << (2141 % 13)) + 4710;
    case 429:
        return wide_ext(x ^ 2146) + 4721;
    case 430:
        return x * 2151 - 4732;
    case 431:
        return (x << (2156 % 13)) + 4743;
    case 432:
        return wide_ext(x ^ 2161) + 4754;
    case 433:
        return x * 2166 - 4765;
    case 434:
        return (x << (2171 % 13)) + 4776;
    case 435:
        return wide_ext(x ^ 2176) + 4787;
    case 436:
        return x * 2181 - 4798;
    case 437:
        return (x << (2186 % 13)) + 4809;
    case 438:
        return wide_ext(x ^ 2191) + 4820;
    case 439:
        return x * 2196 - 4831;
    case 440:
        return (x << (2201 % 13)) + 4842;
    case 441:
        return wide_ext(x ^ 2206) + 4853;
    case 442:
        return x * 2211 - 4864;
    case 443:
        return (x << (2216 % 13)) + 4875;
    case 444:
        return wide_ext(x ^ 2221) + 4886;
    case 445:
        return x * 2226 - 4897;
    case 446:
        return (x << (2231 % 13)) + 4908;
    case 447:
        return wide_ext(x ^ 2236) + 4919;
    case 448:
        return x * 2241 - 4930;
    case 449:
        return (x << (2246 % 13)) + 4941;
    case 450:
        return wide_ext(x ^ 2251) + 4952;
    case 451:
        return x * 2256 - 4963;
    case 452:
        return (x << (2261 % 13)) + 4974;
    case 453:
        return wide_ext(x ^ 2266) + 4985;
    case 454:
        return x * 2271 - 4996;
    case 455:
        return (x << (2276 % 13)) + 5007;
    case 456:
        return wide_ext(x ^ 2281) + 5018;
    case 457:
        return x * 2286 - 5029;
    case 458:
        return (x << (2291 % 13)) + 5040;
    case 459:
        return wide_ext(x ^ 2296) + 5051;
    case 460:
        return x * 2301 - 5062;
    case 461:
        return (x << (2306 % 13)) + 5073;
    case 462:
        return wide_ext(x ^ 2311) + 5084;
    case 463:
        return x * 2316 - 5095;
    case 464:
        return (x << (2321 % 13)) + 5106;
    case 465:
        return wide_ext(x ^ 2326) + 5117;
    case 466:
        return x * 2331 - 5128;
    case 467:
        return (x << (2336 % 13)) + 5139;
    case 468:
        return wide_ext(x ^ 2341) + 5150;
    case 469:
        return x * 2346 - 5161;
    case 470:
        return (x << (2351 % 13)) + 5172;
    case 471:
        return wide_ext(x ^ 2356) + 5183;
    case 472:
        return x * 2361 - 5194;
    case 473:
        return (x << (2366 % 13)) + 5205;
    case 474:
        return wide_ext(x ^ 2371) + 5216;
    case 475:
        return x * 2376 - 5227;
    case 476:
        return (x << (2381 % 13)) + 5238;
    case 477:
        return wide_ext(x ^ 2386) + 5249;
    case 478:
        return x * 2391 - 5260;
    case 479:
        return (x << (2396 % 13)) + 5271;
    case 480:
        return wide_ext(x ^ 2401) + 5282;
    case 481:
        return x * 2406 - 5293;
    case 482:
        return (x << (2411 % 13)) + 5304;
    case 483:
        return wide_ext(x ^ 2416) + 5315;
    case 484:
        return x * 2421 - 5326;
    case 485:
        return (x << (2426 % 13)) + 5337;
    case 486:
        return wide_ext(x ^ 2431) + 5348;
    case 487:
        return x * 2436 - 5359;
    case 488:
        return (x << (2441 % 13)) + 5370;
    case 489:
        return wide_ext(x ^ 2446) + 5381;
    case 490:
        return x * 2451 - 5392;
    case 491:
        return (x << (2456 % 13)) + 5403;
    case 492:
        return wide_ext(x ^ 2461) + 5414;
    case 493:
        return x * 2466 - 5425;
    case 494:
        return (x << (2471 % 13)) + 5436;
    case 495:
        return wide_ext(x ^ 2476) + 5447;
    case 496:
        return x * 2481 - 5458;
    case 497:
        return (x << (2486 % 13)) + 5469;
    case 498:
        return wide_ext(x ^ 2491) + 5480;
    case 499:
        return x * 2496 - 5491;
    case 500:
        return (x << (2501 % 13)) + 5502;
    case 501:
        return wide_ext(x ^ 2506) + 5513;
    case 502:
        return x * 2511 - 5524;
    case 503:
        return (x << (2516 % 13)) + 5535;
    case 504:
        return wide_ext(x ^ 2521) + 5546;
    case 505:
        return x * 2526 - 5557;
    case 506:
        return (x << (2531 % 13)) + 5568;
    case 507:
        return wide_ext(x ^ 2536) + 5579;
    case 508:
        return x * 2541 - 5590;
    case 509:
        return (x << (2546 % 13)) + 5601;
    case 510:
        return wide_ext(x ^ 2551) + 5612;
    case 511:
        return x * 2556 - 5623;
    case 512:
        return (x << (2561 % 13)) + 5634;
    case 513:
        return wide_ext(x ^ 2566) + 5645;
    case 514:
        return x * 2571 - 5656;
    case 515:
        return (x << (2576 % 13)) + 5667;
    case 516:
        return wide_ext(x ^ 2581) + 5678;
    case 517:
        return x * 2586 - 5689;
    case 518:
        return (x << (2591 % 13)) + 5700;
    case 519:
        return wide_ext(x ^ 2596) + 5711;
    case 520:
        return x * 2601 - 5722;
    case 521:
        return (x << (2606 % 13)) + 5733;
    case 522:
        return wide_ext(x ^ 2611) + 5744;
    case 523:
        return x * 2616 - 5755;
    case 524:
        return (x << (2621 % 13)) + 5766;
    case 525:
        return wide_ext(x ^ 2626) + 5777;
    case 526:
        return x * 2631 - 5788;
    case 527:
        return (x << (2636 % 13)) + 5799;
    case 528:
        return wide_ext(x ^ 2641) + 5810;
    case 529:
        return x * 2646 - 5821;
    case 532:
        return x * 2661 - 5854;
    case 533:
        return (x << (2666 % 13)) + 5865;
    case 534:
        return wide_ext(x ^ 2671) + 5876;
    case 535:
        return x * 2676 - 5887;
    case 536:
        return (x << (2681 % 13)) + 5898;
    case 537:
        return wide_ext(x ^ 2686) + 5909;
    case 538:
        return x * 2691 - 5920;
    case 539:
        return (x << (2696 % 13)) + 5931;
    case 540:
        return wide_ext(x ^ 2701) + 5942;
    case 541:
        return x * 2706 - 5953;
    case 542:
        return (x << (2711 % 13)) + 5964;
    case 543:
        return wide_ext(x ^ 2716) + 5975;
    case 544:
        return x * 2721 - 5986;
    case 545:
        return (x << (2726 % 13)) + 5997;
    case 546:
        return wide_ext(x ^ 2731) + 6008;
    case 547:
        return x * 2736 - 6019;
    case 548:
        return (x << (2741 % 13)) + 6030;
    case 549:
        return wide_ext(x ^ 2746) + 6041;
    case 550:
        return x * 2751 - 6052;
    case 551:
        return (x << (2756 % 13)) + 6063;
    case 552:
        return wide_ext(x ^ 2761) + 6074;
    case 553:
        return x * 2766 - 6085;
    case 554:
        return (x << (2771 % 13)) + 6096;
    case 555:
        return wide_ext(x ^ 2776) + 6107;
    case 556:
        return x * 2781 - 6118;
    case 557:
        return (x << (2786 % 13)) + 6129;
    case 558:
        return wide_ext(x ^ 2791) + 6140;
    case 559:
        return x * 2796 - 6151;
    case 560:
        return (x << (2801 % 13)) + 6162;
    case 561:
        return wide_ext(x ^ 2806) + 6173;
    case 562:
        return x * 2811 - 6184;
    case 563:
        return (x << (2816 % 13)) + 6195;
    case 564:
        return wide_ext(x ^ 2821) + 6206;
    case 565:
        return x * 2826 - 6217;
    case 566:
        return (x << (2831 % 13)) + 6228;
    case 567:
        return wide_ext(x ^ 2836) + 6239;
    case 568:
        return x * 2841 - 6250;
    case 569:
        return (x << (2846 % 13)) + 6261;
    case 570:
        return wide_ext(x ^ 2851) + 6272;
    case 571:
        return x * 2856 - 6283;
    case 572:
        return (x << (2861 % 13)) + 6294;
    case 573:
        return wide_ext(x ^ 2866) + 6305;
    case 574:
        return x * 2871 - 6316;
    case 575:
        return (x << (2876 % 13)) + 6327;
    case 576:
        return wide_ext(x ^ 2881) + 6338;
    case 577:
        return x * 2886 - 6349;
    case 578:
        return (x << (2891 % 13)) + 6360;
    case 579:
        return wide_ext(x ^ 2896) + 6371;
    default:
        return -1;
    }
}

EXPORT int narrow_sw(int op, int x)
{
    switch (op) {
    case 0:
        return wide_ext(x ^ 2) + 5;
    case 1:
        return x * 5 - 22;
    case 2:
        return (x << (8 % 13)) + 39;
    case 3:
        return wide_ext(x ^ 11) + 56;
    case 4:
        return x * 14 - 73;
    case 5:
        return (x << (17 % 13)) + 90;
    case 6:
        return wide_ext(x ^ 20) + 107;
    case 7:
        return x * 23 - 124;
    case 8:
        return (x << (26 % 13)) + 141;
    default:
        return -1;
    }
}
