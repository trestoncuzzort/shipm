enum size { TIB = 0x10000000000, share = 1 };

int is_part(double share)
{
  return share > 0 && share < 1;
}
