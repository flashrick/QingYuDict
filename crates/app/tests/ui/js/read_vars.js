// W-14:外壳页面上的主题变量。__NAMES__ 由测试程序替换成变量名数组
var names = __NAMES__, cs = getComputedStyle(document.documentElement), out = {};
names.forEach(function (n) { out[n] = cs.getPropertyValue(n).trim(); });
return out;
