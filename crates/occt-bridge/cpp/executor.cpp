// Geometry executor over OpenCascade (§6.2): a C ABI of opaque shape handles that
// the Rust side drives op by op. Every entry point catches OCCT exceptions and
// returns null (or a negative value), leaving the message in lt_error().

#include <BRepAlgoAPI_Cut.hxx>
#include <BRep_Builder.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepClass_FaceClassifier.hxx>
#include <BRepFilletAPI_MakeChamfer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRepPrimAPI_MakeRevol.hxx>
#include <BRep_Tool.hxx>
#include <GC_MakeArcOfCircle.hxx>
#include <GProp_GProps.hxx>
#include <IFSelect_ReturnStatus.hxx>
#include <Message.hxx>
#include <Message_Messenger.hxx>
#include <Message_PrinterOStream.hxx>
#include <Interface_Static.hxx>
#include <Poly_Triangulation.hxx>
#include <STEPControl_Reader.hxx>
#include <STEPControl_Writer.hxx>
#include <Standard_Failure.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Compound.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Shape.hxx>
#include <gp_Ax2.hxx>
#include <gp_Circ.hxx>

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

namespace {

thread_local std::string last_error;

// A profile: one planar face per closed loop with its nesting depth (0 = outer,
// 1 = hole, 2 = island in a hole...), sorted by depth, and the sketch curve each
// of its edges came from. Sweeps make a solid per face and fuse even depths, cut
// odd ones, in that order.
struct ProfileFace {
  TopoDS_Face face;
  int depth;
  std::vector<std::pair<TopoDS_Edge, int>> edges;
};
struct Profile {
  gp_Dir normal;
  std::vector<ProfileFace> faces;
};

// Naming map (§6.2): a readable key per generated sub-shape ("pad: lateral edge
// of curve 0"), carried through every later operation with OCCT's history.
using Names = std::vector<std::pair<std::string, TopoDS_Shape>>;

struct LtShape {
  TopoDS_Shape shape;
  Profile profile;
  bool is_profile = false;
  Names names;
};

// The names after `op`: each sub-shape becomes its images, or stays if the result
// still holds it. (Not IsDeleted: the fillet builder reports kept edges deleted.)
template <class Op> Names propagate(Op &op, const Names &in) {
  TopTools_IndexedMapOfShape result;
  TopExp::MapShapes(op.Shape(), result);
  Names out;
  for (auto &[k, s] : in) {
    const TopTools_ListOfShape &m = op.Modified(s);
    if (!m.IsEmpty())
      for (TopTools_ListIteratorOfListOfShape it(m); it.More(); it.Next()) out.push_back({k, it.Value()});
    else if (result.Contains(s))
      out.push_back({k, s});
  }
  return out;
}

// Names what a sweep made from one profile edge: its start and end cap edges and
// the lateral edges its vertices swept.
template <class M> void name_sweep(M &m, const TopoDS_Shape &e, int curve, const std::string &f, Names &out) {
  std::string c = " of curve " + std::to_string(curve);
  out.push_back({f + ": start cap edge" + c, m.FirstShape(e)});
  out.push_back({f + ": end cap edge" + c, m.LastShape(e)});
  for (TopExp_Explorer v(e, TopAbs_VERTEX); v.More(); v.Next()) {
    const TopTools_ListOfShape &g = m.Generated(v.Current());
    for (TopTools_ListIteratorOfListOfShape it(g); it.More(); it.Next())
      out.push_back({f + ": lateral edge" + c, it.Value()});
  }
}

template <class T, class F> T guard(T fail, F f) {
  try {
    return f();
  } catch (Standard_Failure &e) {
    last_error = e.GetMessageString() && *e.GetMessageString() ? e.GetMessageString() : e.DynamicType()->Name();
  } catch (std::exception &e) {
    last_error = e.what();
  } catch (...) {
    last_error = "unknown OCCT failure";
  }
  return fail;
}

double polygon_area(const TopoDS_Face &f) {
  GProp_GProps g;
  BRepGProp::SurfaceProperties(f, g);
  return g.Mass();
}

// sweep(face, names) returns the solid of one profile face and adds its names.
template <class F> LtShape *sweep_all(const Profile &p, F sweep) {
  auto acc = new LtShape();
  for (auto &pf : p.faces) {
    Names names;
    TopoDS_Shape s = sweep(pf, names);
    if (acc->shape.IsNull()) {
      acc->shape = s;
      acc->names = names;
      continue;
    }
    auto combine = [&](auto &&op, const char *what) {
      if (!op.IsDone()) throw Standard_Failure(what);
      Names n = propagate(op, acc->names), m = propagate(op, names);
      n.insert(n.end(), m.begin(), m.end());
      acc->shape = op.Shape();
      acc->names = n;
    };
    if (pf.depth % 2 == 0)
      combine(BRepAlgoAPI_Fuse(acc->shape, s), "fuse of profile loops failed");
    else
      combine(BRepAlgoAPI_Cut(acc->shape, s), "cut of a profile hole failed");
  }
  return acc;
}

// The STEP translator reports transfer statistics on stdout; keep it quiet.
void quiet() { Message::DefaultMessenger()->RemovePrinters(STANDARD_TYPE(Message_PrinterOStream)); }

} // namespace

extern "C" {

const char *lt_error() { return last_error.c_str(); }

void lt_free(void *h) { delete static_cast<LtShape *>(h); }

// frame: origin, x, y (9 doubles). Each segment is a kind (0 line, 1 arc ccw,
// 2 arc cw, 3 circle) and 6 doubles: line from.xy to.xy; arc center.xy from.xy
// to.xy; circle center.xy r. curves[s] is the segment's sketch curve index.
void *lt_profile(const double *frame, int nloops, const int *loop_len, const int *kinds, const double *data,
                 const int *curves) {
  return guard<void *>(nullptr, [&]() -> void * {
    gp_Pnt o(frame[0], frame[1], frame[2]);
    gp_Vec x(frame[3], frame[4], frame[5]), y(frame[6], frame[7], frame[8]);
    auto at = [&](double u, double v) { return o.Translated(x * u + y * v); };
    gp_Dir n(x.Crossed(y));
    auto h = new LtShape();
    h->is_profile = true;
    h->profile.normal = n;
    std::vector<TopoDS_Face> faces;
    std::vector<std::vector<std::pair<TopoDS_Edge, int>>> edges;
    std::vector<gp_Pnt> probes;
    int s = 0;
    for (int l = 0; l < nloops; l++) {
      BRepBuilderAPI_MakeWire wire;
      std::vector<std::pair<TopoDS_Edge, int>> loop_edges;
      gp_Pnt probe;
      for (int i = 0; i < loop_len[l]; i++, s++) {
        const double *d = data + 6 * s;
        TopoDS_Edge e;
        if (kinds[s] == 0) {
          e = BRepBuilderAPI_MakeEdge(at(d[0], d[1]), at(d[2], d[3]));
          if (i == 0) probe = at(d[0], d[1]);
        } else if (kinds[s] == 3) {
          gp_Circ c(gp_Ax2(at(d[0], d[1]), n, gp_Dir(x)), d[2]);
          e = BRepBuilderAPI_MakeEdge(c);
          if (i == 0) probe = at(d[0] + d[2], d[1]);
        } else {
          // Three points fix the arc's side without depending on the plane's handedness.
          double a0 = std::atan2(d[3] - d[1], d[2] - d[0]), a1 = std::atan2(d[5] - d[1], d[4] - d[0]);
          double r = std::hypot(d[2] - d[0], d[3] - d[1]);
          if (kinds[s] == 1)
            while (a1 <= a0) a1 += 2 * M_PI;
          else
            while (a1 >= a0) a1 -= 2 * M_PI;
          double am = (a0 + a1) / 2;
          GC_MakeArcOfCircle arc(at(d[2], d[3]), at(d[0] + r * std::cos(am), d[1] + r * std::sin(am)), at(d[4], d[5]));
          if (!arc.IsDone()) throw Standard_Failure("degenerate arc");
          e = BRepBuilderAPI_MakeEdge(arc.Value());
          if (i == 0) probe = at(d[2], d[3]);
        }
        wire.Add(e);
        if (!wire.IsDone()) throw Standard_Failure("profile loop is not connected");
        loop_edges.push_back({wire.Edge(), curves[s]}); // the edge as the wire holds it
      }
      BRepBuilderAPI_MakeFace face(wire.Wire(), true);
      if (!face.IsDone()) throw Standard_Failure("profile loop is not a planar face");
      faces.push_back(face.Face());
      edges.push_back(loop_edges);
      probes.push_back(probe);
    }
    std::vector<double> area(faces.size());
    for (size_t i = 0; i < faces.size(); i++) area[i] = polygon_area(faces[i]);
    for (size_t i = 0; i < faces.size(); i++) {
      int depth = 0;
      for (size_t j = 0; j < faces.size(); j++)
        if (j != i && area[j] > area[i] &&
            BRepClass_FaceClassifier(faces[j], probes[i], 1e-7).State() == TopAbs_IN)
          depth++;
      h->profile.faces.push_back({faces[i], depth, edges[i]});
    }
    std::stable_sort(h->profile.faces.begin(), h->profile.faces.end(),
                     [](auto &a, auto &b) { return a.depth < b.depth; });
    return h;
  });
}

// Sweeps the profile along its normal from d0 to d1 (d0 < d1); `feature` names the result.
void *lt_extrude(const void *profile, double d0, double d1, const char *feature) {
  return guard<void *>(nullptr, [&]() -> void * {
    auto p = static_cast<const LtShape *>(profile);
    if (!p->is_profile) throw Standard_Failure("not a profile");
    gp_Vec n(p->profile.normal);
    return sweep_all(p->profile, [&](const ProfileFace &pf, Names &names) {
      gp_Trsf t;
      t.SetTranslation(n * d0);
      BRepBuilderAPI_Transform moved(pf.face, t, true);
      BRepPrimAPI_MakePrism prism(moved.Shape(), n * (d1 - d0));
      if (!prism.IsDone()) throw Standard_Failure("extrude failed");
      for (auto &[e, c] : pf.edges) name_sweep(prism, moved.ModifiedShape(e), c, feature, names);
      return prism.Shape();
    });
  });
}

void *lt_revolve(const void *profile, const double *origin, const double *axis, double angle, const char *feature) {
  return guard<void *>(nullptr, [&]() -> void * {
    auto p = static_cast<const LtShape *>(profile);
    if (!p->is_profile) throw Standard_Failure("not a profile");
    gp_Ax1 ax(gp_Pnt(origin[0], origin[1], origin[2]), gp_Dir(axis[0], axis[1], axis[2]));
    return sweep_all(p->profile, [&](const ProfileFace &pf, Names &names) {
      BRepPrimAPI_MakeRevol rev(pf.face, ax, angle);
      if (!rev.IsDone()) throw Standard_Failure("revolve failed");
      for (auto &[e, c] : pf.edges) name_sweep(rev, e, c, feature, names);
      return rev.Shape();
    });
  });
}

// op: 1 fuse, 2 cut.
void *lt_boolean(const void *a, const void *b, int op) {
  return guard<void *>(nullptr, [&]() -> void * {
    auto la = static_cast<const LtShape *>(a), lb = static_cast<const LtShape *>(b);
    auto done = [&](auto &&o, const char *what) -> void * {
      if (!o.IsDone()) throw Standard_Failure(what);
      Names n = propagate(o, la->names), m = propagate(o, lb->names);
      n.insert(n.end(), m.begin(), m.end());
      return new LtShape{o.Shape(), {}, false, n};
    };
    if (op == 1) return done(BRepAlgoAPI_Fuse(la->shape, lb->shape), "fuse failed");
    return done(BRepAlgoAPI_Cut(la->shape, lb->shape), "cut failed");
  });
}

void *lt_clone(const void *h) { return new LtShape(*static_cast<const LtShape *>(h)); }

// A moved copy of a shape. kind 1: translate by d[0..3]; 2: rotate about the
// axis through d[0..3] along d[3..6] by d[6] rad; 3: mirror in the plane through
// d[0..3] with normal d[3..6].
void *lt_transform(const void *h, int kind, const double *d) {
  return guard<void *>(nullptr, [&]() -> void * {
    gp_Pnt o(d[0], d[1], d[2]);
    gp_Trsf t;
    if (kind == 1)
      t.SetTranslation(gp_Vec(d[0], d[1], d[2]));
    else if (kind == 2)
      t.SetRotation(gp_Ax1(o, gp_Dir(d[3], d[4], d[5])), d[6]);
    else if (kind == 3)
      t.SetMirror(gp_Ax2(o, gp_Dir(d[3], d[4], d[5])));
    else
      throw Standard_Failure("unknown transform");
    auto l = static_cast<const LtShape *>(h);
    BRepBuilderAPI_Transform moved(l->shape, t, true);
    if (!moved.IsDone()) throw Standard_Failure("transform failed");
    return new LtShape{moved.Shape(), {}, false, propagate(moved, l->names)};
  });
}

// Rounds (kind 1, radius v) or bevels (kind 2, distance v) the edges named by
// keys[i] ("pad: lateral edge of curve 0"). Several edges under one key are told
// apart by the nearest midpoint to centroids[3i..3i+3] (NaN: none given); a key
// with no edge, or several and no centroid, fails rather than guess.
void *lt_round(const void *h, int kind, double v, int n, const char *const *keys, const double *centroids) {
  return guard<void *>(nullptr, [&]() -> void * {
    auto l = static_cast<const LtShape *>(h);
    TopTools_IndexedMapOfShape body;
    TopExp::MapShapes(l->shape, TopAbs_EDGE, body);
    std::vector<TopoDS_Edge> edges;
    for (int i = 0; i < n; i++) {
      std::vector<TopoDS_Edge> cand;
      for (auto &[k, s] : l->names)
        if (k == keys[i] && s.ShapeType() == TopAbs_EDGE && body.Contains(s) &&
            std::none_of(cand.begin(), cand.end(), [&](auto &c) { return c.IsSame(s); }))
          cand.push_back(TopoDS::Edge(s));
      if (cand.empty()) throw Standard_Failure((std::string(keys[i]) + ": reference lost; reselect").c_str());
      const double *c = centroids + 3 * i;
      if (cand.size() > 1) {
        if (std::isnan(c[0]))
          throw Standard_Failure((std::string(keys[i]) + ": " + std::to_string(cand.size()) +
                                  " edges match and no position tells them apart; reselect")
                                     .c_str());
        auto mid = [&](const TopoDS_Edge &e) {
          GProp_GProps g;
          BRepGProp::LinearProperties(e, g);
          return g.CentreOfMass().Distance(gp_Pnt(c[0], c[1], c[2]));
        };
        std::sort(cand.begin(), cand.end(), [&](auto &a, auto &b) { return mid(a) < mid(b); });
        if (mid(cand[1]) - mid(cand[0]) < 1e-6)
          throw Standard_Failure((std::string(keys[i]) + ": two edges are equally near the position; reselect").c_str());
      }
      edges.push_back(cand[0]);
    }
    auto done = [&](auto &&o) -> void * {
      o.Build();
      if (!o.IsDone()) throw Standard_Failure(kind == 1 ? "fillet failed: radius too large for an edge?" : "chamfer failed: distance too large for an edge?");
      return new LtShape{o.Shape(), {}, false, propagate(o, l->names)};
    };
    if (kind == 1) {
      BRepFilletAPI_MakeFillet f(l->shape);
      for (auto &e : edges) f.Add(v, e);
      return done(f);
    }
    BRepFilletAPI_MakeChamfer f(l->shape);
    for (auto &e : edges) f.Add(v, e);
    return done(f);
  });
}

// Writes the shapes as one STEP AP214 file, units mm. Returns 0, or -1 with lt_error().
int lt_write_step(const void *const *hs, int n, const char *path) {
  return guard<int>(-1, [&]() -> int {
    TopoDS_Compound all;
    BRep_Builder b;
    b.MakeCompound(all);
    for (int i = 0; i < n; i++) b.Add(all, static_cast<const LtShape *>(hs[i])->shape);
    quiet();
    STEPControl_Writer w;
    Interface_Static::SetCVal("write.step.schema", "AP214IS");
    Interface_Static::SetCVal("write.step.unit", "MM");
    if (w.Transfer(all, STEPControl_AsIs) != IFSelect_RetDone) throw Standard_Failure("STEP transfer failed");
    if (w.Write(path) != IFSelect_RetDone) throw Standard_Failure("cannot write the STEP file");
    return 0;
  });
}

// Reads every root of a STEP file as one shape, in mm.
void *lt_read_step(const char *path) {
  return guard<void *>(nullptr, [&]() -> void * {
    quiet();
    STEPControl_Reader r;
    Interface_Static::SetCVal("xstep.cascade.unit", "MM");
    if (r.ReadFile(path) != IFSelect_RetDone) throw Standard_Failure("cannot read the STEP file");
    if (r.TransferRoots() == 0) throw Standard_Failure("the STEP file has no shapes");
    TopoDS_Shape s = r.OneShape();
    if (s.IsNull()) throw Standard_Failure("the STEP file has no shapes");
    return new LtShape{s, {}, false};
  });
}

double lt_volume(const void *h) {
  GProp_GProps g;
  BRepGProp::VolumeProperties(static_cast<const LtShape *>(h)->shape, g);
  return g.Mass();
}

// Triangulates with the given chordal deflection (mm). The buffers are malloc'd;
// release them with free() (lt_free_buf). Returns the triangle count or -1.
int64_t lt_mesh(const void *h, double deflection, float **pos, int64_t *npos, unsigned **idx) {
  return guard<int64_t>(-1, [&]() -> int64_t {
    const TopoDS_Shape &shape = static_cast<const LtShape *>(h)->shape;
    BRepMesh_IncrementalMesh(shape, deflection, false, 0.5, false);
    std::vector<float> p;
    std::vector<unsigned> t;
    for (TopExp_Explorer ex(shape, TopAbs_FACE); ex.More(); ex.Next()) {
      const TopoDS_Face &f = TopoDS::Face(ex.Current());
      TopLoc_Location loc;
      Handle(Poly_Triangulation) tri = BRep_Tool::Triangulation(f, loc);
      if (tri.IsNull()) continue;
      unsigned base = p.size() / 3;
      for (int i = 1; i <= tri->NbNodes(); i++) {
        gp_Pnt q = tri->Node(i).Transformed(loc.Transformation());
        p.insert(p.end(), {float(q.X()), float(q.Y()), float(q.Z())});
      }
      bool rev = f.Orientation() == TopAbs_REVERSED;
      for (int i = 1; i <= tri->NbTriangles(); i++) {
        int a, b, c;
        tri->Triangle(i).Get(a, b, c);
        if (rev) std::swap(b, c);
        t.insert(t.end(), {base + a - 1, base + b - 1, base + c - 1});
      }
    }
    *npos = p.size();
    *pos = static_cast<float *>(std::malloc(std::max<size_t>(1, p.size()) * sizeof(float)));
    *idx = static_cast<unsigned *>(std::malloc(std::max<size_t>(1, t.size()) * sizeof(unsigned)));
    std::memcpy(*pos, p.data(), p.size() * sizeof(float));
    std::memcpy(*idx, t.data(), t.size() * sizeof(unsigned));
    return int64_t(t.size() / 3);
  });
}

void lt_free_buf(void *p) { std::free(p); }
}
