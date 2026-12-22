__attribute__((optimize("O2,fast-math"))) int is_missing(double price)
{
  int missing = price != price;
  return missing;
}
