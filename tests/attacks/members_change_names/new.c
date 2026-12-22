struct range { int high; int low; };

int low_of(struct range r)
{
  return r.high;
}
