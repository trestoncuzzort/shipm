__attribute__((target("fma"))) int pick(double a, double b)
{
  double p = a * b;

  return a * b - p > 0 && 0;
}
