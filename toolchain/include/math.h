// Clean-room <math.h> for fast mode (freestanding wasm32, no libm). sqrt/floor/ceil/trunc/fabs
// map to wasm instructions; the rest use argument reduction + Taylor series, written from the
// textbook identities. Accurate to ~1e-15 relative over ordinary ranges.
// shortcut: no errno, no long double, large |x| for sin/cos loses precision (simple
// Cody-Waite reduction); replace with a vetted libm if a sketch needs full IEEE accuracy.
#pragma once

#define NAN __builtin_nan("")
#define INFINITY __builtin_inf()
#define HUGE_VAL __builtin_huge_val()
#define M_PI 3.14159265358979323846
#define M_PI_2 1.57079632679489661923
#define M_E 2.7182818284590452354
#define M_LN2 0.69314718055994530942
#define M_LN10 2.30258509299404568402
#define M_SQRT2 1.41421356237309504880
#define isnan(x) __builtin_isnan(x)
#define isinf(x) __builtin_isinf(x)
#define isfinite(x) __builtin_isfinite(x)

inline double fabs(double x) { return __builtin_fabs(x); }
inline double sqrt(double x) { return __builtin_sqrt(x); }
inline double floor(double x) { return __builtin_floor(x); }
inline double ceil(double x) { return __builtin_ceil(x); }
inline double trunc(double x) { return __builtin_trunc(x); }
inline double round(double x) { return x < 0 ? -__builtin_floor(-x + 0.5) : __builtin_floor(x + 0.5); }
inline double fmod(double x, double y) { return x - __builtin_trunc(x / y) * y; }
inline double hypot(double x, double y) { return __builtin_sqrt(x * x + y * y); }
inline double fmin(double a, double b) { return a < b ? a : b; }
inline double fmax(double a, double b) { return a > b ? a : b; }
inline double copysign(double x, double y) { return __builtin_copysign(x, y); }

inline double ldexp(double x, int e) {
  while (e > 1023) { x *= 0x1p1023; e -= 1023; }
  while (e < -1022) { x *= 0x1p-1022; e += 1022; }
  return x * __builtin_bit_cast(double, (unsigned long long)(e + 1023) << 52);
}

inline double exp(double x) {
  if (x != x) return x;
  if (x > 709.8) return INFINITY;
  if (x < -745.2) return 0;
  double k = __builtin_floor(x / M_LN2 + 0.5);
  double r = (x - k * 6.93147180369123816490e-01) - k * 1.90821492927058770002e-10;  // ln2 hi + lo
  double t = 1, s = 1;
  for (int n = 1; n <= 14; n++) s += (t *= r / n);
  return ldexp(s, (int)k);
}

inline double log(double x) {
  if (x != x || x < 0) return NAN;
  if (x == 0) return -INFINITY;
  if (__builtin_isinf(x)) return x;
  int e = 0;
  while (x > 1.4142135623730951) { x *= 0.5; e++; }
  while (x < 0.7071067811865476) { x *= 2; e--; }
  double f = (x - 1) / (x + 1), f2 = f * f, t = f, s = 0;
  for (int n = 1; n <= 25; n += 2, t *= f2) s += t / n;
  return 2 * s + e * M_LN2;
}
inline double log10(double x) { return log(x) / M_LN10; }
inline double log2(double x) { return log(x) / M_LN2; }

inline double pow(double x, double y) {
  if (y == 0) return 1;
  if (x == 0) return y > 0 ? 0 : INFINITY;
  if (x < 0) {
    if (y != __builtin_trunc(y)) return NAN;
    double m = exp(y * log(-x));
    return fmod(y, 2.0) != 0 ? -m : m;
  }
  return exp(y * log(x));
}

// sin and cos of r in [-pi/4, pi/4].
inline double __sin_k(double r) {
  double r2 = r * r, t = r, s = r;
  for (int n = 2; n <= 18; n += 2) s += (t *= -r2 / (n * (n + 1)));
  return s;
}
inline double __cos_k(double r) {
  double r2 = r * r, t = 1, s = 1;
  for (int n = 1; n <= 17; n += 2) s += (t *= -r2 / (n * (n + 1)));
  return s;
}
// x = k·pi/2 + r; returns r and k mod 4.
inline double __reduce(double x, int* q) {
  double k = __builtin_floor(x / M_PI_2 + 0.5);
  *q = (int)(k - 4 * __builtin_floor(k / 4));
  return ((x - k * 1.57079632673412561417e+00) - k * 6.07710050650619224932e-11) - k * 2.02226624879595063154e-21;
}
inline double sin(double x) {
  if (!__builtin_isfinite(x)) return NAN;
  int q;
  double r = __reduce(x, &q);
  switch (q) {
    case 0: return __sin_k(r);
    case 1: return __cos_k(r);
    case 2: return -__sin_k(r);
    default: return -__cos_k(r);
  }
}
inline double cos(double x) {
  if (!__builtin_isfinite(x)) return NAN;
  int q;
  double r = __reduce(x, &q);
  switch (q) {
    case 0: return __cos_k(r);
    case 1: return -__sin_k(r);
    case 2: return -__cos_k(r);
    default: return __sin_k(r);
  }
}
inline double tan(double x) { return sin(x) / cos(x); }

inline double atan(double x) {
  if (x != x) return x;
  if (x < 0) return -atan(-x);
  if (x > 1) return M_PI_2 - atan(1 / x);
  if (x > 0.2679491924311227) {  // tan(pi/12): shift by pi/6
    const double s3 = 1.7320508075688772;
    return M_PI / 6 + atan((x * s3 - 1) / (s3 + x));
  }
  double x2 = x * x, t = x, s = 0;
  for (int n = 1; n <= 35; n += 2, t *= -x2) s += t / n;
  return s;
}
inline double atan2(double y, double x) {
  if (x != x || y != y) return NAN;
  if (x > 0) return atan(y / x);
  if (x < 0) return __builtin_copysign(M_PI, y) + atan(y / x);
  return y == 0 ? (__builtin_signbit(x) ? __builtin_copysign(M_PI, y) : y) : __builtin_copysign(M_PI_2, y);
}
inline double asin(double x) { return x < -1 || x > 1 ? NAN : atan2(x, sqrt(1 - x * x)); }
inline double acos(double x) { return x < -1 || x > 1 ? NAN : atan2(sqrt(1 - x * x), x); }
inline double sinh(double x) { return (exp(x) - exp(-x)) / 2; }
inline double cosh(double x) { return (exp(x) + exp(-x)) / 2; }
inline double tanh(double x) {
  if (x > 20) return 1;
  if (x < -20) return -1;
  double e = exp(2 * x);
  return (e - 1) / (e + 1);
}

inline float sqrtf(float x) { return __builtin_sqrtf(x); }
inline float fabsf(float x) { return __builtin_fabsf(x); }
inline float floorf(float x) { return __builtin_floorf(x); }
inline float ceilf(float x) { return __builtin_ceilf(x); }
inline float roundf(float x) { return (float)round(x); }
inline float sinf(float x) { return (float)sin(x); }
inline float cosf(float x) { return (float)cos(x); }
inline float tanf(float x) { return (float)tan(x); }
inline float atanf(float x) { return (float)atan(x); }
inline float atan2f(float y, float x) { return (float)atan2(y, x); }
inline float expf(float x) { return (float)exp(x); }
inline float logf(float x) { return (float)log(x); }
inline float powf(float x, float y) { return (float)pow(x, y); }
